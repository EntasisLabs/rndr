//! Level sequencer with centripetal Catmull-Rom camera rails, multi-shot cuts, and event cues.

use std::collections::BTreeMap;

use glam::Vec3;
use rndr_core::motion::Easing;

use crate::{Ease, Fog, OrbitCamera, Scene3d};

/// Samples per spline segment used to build the arc-length lookup table on [`CameraRail`].
const LUT_SAMPLES_PER_SEGMENT: usize = 64;

/// Minimum knot parameter difference before falling back to linear midpoint interpolation.
const KNOT_EPSILON: f32 = 1e-6;

/// Step size in normalized arc-length space for finite-difference tangent estimation.
const TANGENT_EPSILON: f32 = 1e-3;

/// Safety cap on loop wraps evaluated within a single [`Sequencer::step`] call.
const MAX_LOOP_WRAPS_PER_STEP: usize = 64;

/// Well-known [`ScalarTrack`] name controlling [`Scene3d::exposure`].
pub const TRACK_EXPOSURE: &str = "exposure";

/// Well-known [`ScalarTrack`] name controlling [`Fog::density`] on [`Scene3d::fog`].
pub const TRACK_FOG_DENSITY: &str = "fog_density";

/// Well-known [`ScalarTrack`] name controlling [`Scene3d::ssr_strength`].
pub const TRACK_SSR_STRENGTH: &str = "ssr_strength";

/// Well-known [`ScalarTrack`] name controlling [`PostProcess::dof_aperture`](crate::PostProcess::dof_aperture).
pub const TRACK_DOF_APERTURE: &str = "dof_aperture";

/// Well-known [`ScalarTrack`] name controlling [`Light::intensity`](crate::Light::intensity) on [`Scene3d::light`].
pub const TRACK_LIGHT_INTENSITY: &str = "light_intensity";

/// Evaluates an [`Ease`] curve on a normalized progress value in `0.0..=1.0`.
fn apply_ease(ease: Ease, u: f32) -> f32 {
    let clamped = if u.is_finite() {
        u.clamp(0.0, 1.0)
    } else {
        0.0
    };
    match ease {
        Ease::Smooth => Easing::EaseInOut.eval(clamped),
        Ease::Linear => clamped,
        Ease::Hold => 0.0,
    }
}

/// Safe affine interpolation between `pa` (at `ta`) and `pb` (at `tb`) evaluated at `t`.
#[inline]
fn affine_interp(pa: Vec3, pb: Vec3, ta: f32, tb: f32, t: f32) -> Vec3 {
    let denom = tb - ta;
    if denom.abs() <= KNOT_EPSILON {
        pa.lerp(pb, 0.5)
    } else {
        pa + (pb - pa) * ((t - ta) / denom)
    }
}

/// Evaluates a single centripetal Catmull-Rom spline segment (`alpha = 0.5`) between `p1` and `p2`.
///
/// Using `alpha = 0.5` prevents self-intersections, cusps, and overshoot across unevenly spaced knots.
fn eval_centripetal_segment(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, s: f32) -> Vec3 {
    let s = s.clamp(0.0, 1.0);
    if (p2 - p1).length_squared() <= 1e-12 {
        return p1.lerp(p2, s);
    }

    let t0 = 0.0_f32;
    let t1 = t0 + (p1 - p0).length().sqrt();
    let t2 = t1 + (p2 - p1).length().sqrt();
    let t3 = t2 + (p3 - p2).length().sqrt();

    if (t2 - t1).abs() <= KNOT_EPSILON {
        return p1.lerp(p2, s);
    }

    let t = t1 + s * (t2 - t1);

    let a1 = affine_interp(p0, p1, t0, t1, t);
    let a2 = affine_interp(p1, p2, t1, t2, t);
    let a3 = affine_interp(p2, p3, t2, t3, t);

    let b1 = affine_interp(a1, a2, t0, t2, t);
    let b2 = affine_interp(a2, a3, t1, t3, t);

    affine_interp(b1, b2, t1, t2, t)
}

/// Arc-length parameterized 3D centripetal Catmull-Rom spline rail (`alpha = 0.5`).
///
/// Sampling at normalized `u in 0.0..=1.0` advances at constant world-space speed even when
/// control points are unevenly spaced. Rails with 0, 1, or 2 points are handled safely without
/// panicking or producing `NaN` values.
#[derive(Clone, Debug, PartialEq)]
pub struct CameraRail {
    points: Vec<Vec3>,
    closed: bool,
    arc_lengths: Vec<f32>,
    total_length: f32,
}

impl CameraRail {
    /// Builds a centripetal Catmull-Rom rail from `points` and precomputes its arc-length table.
    ///
    /// When `closed` is `true` and at least two points are provided, the spline loops smoothly
    /// from the final point back to the first point.
    pub fn new(points: Vec<Vec3>, closed: bool) -> Self {
        let mut rail = Self {
            points,
            closed,
            arc_lengths: Vec::new(),
            total_length: 0.0,
        };
        rail.rebuild_lut();
        rail
    }

    /// Control points defining this rail.
    pub fn points(&self) -> &[Vec3] {
        &self.points
    }

    /// Whether the rail connects its end back to its start in a closed loop.
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// Approximate total world-space arc length of the rail.
    pub fn total_length(&self) -> f32 {
        self.total_length
    }

    /// Samples a world-space position along the rail at normalized arc-length `u` (`0.0..=1.0`).
    pub fn sample_position(&self, u: f32) -> Vec3 {
        match self.points.len() {
            0 => Vec3::ZERO,
            1 => self.points[0],
            _ => {
                let norm_u = self.normalize_u(u);
                let raw_t = self.arc_u_to_raw_t(norm_u);
                self.eval_raw(raw_t)
            }
        }
    }

    /// Samples the unit forward tangent along the rail at normalized arc-length `u` (`0.0..=1.0`).
    ///
    /// Falls back to [`Vec3::NEG_Z`] when the rail is empty, has a single point, or has zero length.
    pub fn sample_tangent(&self, u: f32) -> Vec3 {
        if self.points.len() < 2 || self.total_length <= 1e-6 {
            return Vec3::NEG_Z;
        }

        let norm_u = self.normalize_u(u);
        let (u_prev, u_next) = if self.closed {
            (
                (norm_u - TANGENT_EPSILON).rem_euclid(1.0),
                (norm_u + TANGENT_EPSILON).rem_euclid(1.0),
            )
        } else {
            (
                (norm_u - TANGENT_EPSILON).max(0.0),
                (norm_u + TANGENT_EPSILON).min(1.0),
            )
        };

        let delta = self.sample_position(u_next) - self.sample_position(u_prev);
        if delta.length_squared() > 1e-12 {
            return delta.normalize();
        }

        // Fallback for locally flat or duplicate-knot spans.
        let wide_eps = 0.05_f32;
        let (w_prev, w_next) = if self.closed {
            (
                (norm_u - wide_eps).rem_euclid(1.0),
                (norm_u + wide_eps).rem_euclid(1.0),
            )
        } else {
            ((norm_u - wide_eps).max(0.0), (norm_u + wide_eps).min(1.0))
        };
        let wide_delta = self.sample_position(w_next) - self.sample_position(w_prev);
        if wide_delta.length_squared() > 1e-12 {
            return wide_delta.normalize();
        }

        let chord = self.points[self.points.len() - 1] - self.points[0];
        if chord.length_squared() > 1e-12 {
            chord.normalize()
        } else {
            Vec3::NEG_Z
        }
    }

    fn segment_count(&self) -> usize {
        let n = self.points.len();
        if n < 2 {
            0
        } else if self.closed {
            n
        } else {
            n - 1
        }
    }

    fn normalize_u(&self, u: f32) -> f32 {
        if !u.is_finite() {
            return 0.0;
        }
        if self.closed {
            if (u - 1.0).abs() <= f32::EPSILON {
                1.0
            } else {
                u.rem_euclid(1.0)
            }
        } else {
            u.clamp(0.0, 1.0)
        }
    }

    fn rebuild_lut(&mut self) {
        let segments = self.segment_count();
        if segments == 0 {
            self.arc_lengths.clear();
            self.total_length = 0.0;
            return;
        }

        let total_steps = segments * LUT_SAMPLES_PER_SEGMENT;
        let mut table = Vec::with_capacity(total_steps + 1);
        let mut prev = self.eval_raw(0.0);
        let mut accum = 0.0_f32;
        table.push(0.0);

        for step in 1..=total_steps {
            let raw_t = step as f32 / LUT_SAMPLES_PER_SEGMENT as f32;
            let pos = self.eval_raw(raw_t);
            accum += (pos - prev).length();
            table.push(accum);
            prev = pos;
        }

        self.total_length = accum;
        self.arc_lengths = table;
    }

    fn arc_u_to_raw_t(&self, u: f32) -> f32 {
        let segments = self.segment_count();
        if segments == 0 {
            return 0.0;
        }
        if self.total_length <= 1e-6 || self.arc_lengths.len() < 2 {
            return u * segments as f32;
        }

        let target_dist = (u * self.total_length).clamp(0.0, self.total_length);
        let idx = self.arc_lengths.partition_point(|&d| d < target_dist);
        if idx == 0 {
            return 0.0;
        }
        let hi = idx.min(self.arc_lengths.len() - 1);
        let lo = hi - 1;
        let d0 = self.arc_lengths[lo];
        let d1 = self.arc_lengths[hi];
        let span = d1 - d0;
        let frac = if span > 1e-7 {
            ((target_dist - d0) / span).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (lo as f32 + frac) / LUT_SAMPLES_PER_SEGMENT as f32
    }

    fn eval_raw(&self, raw_t: f32) -> Vec3 {
        let n = self.points.len();
        if n == 0 {
            return Vec3::ZERO;
        }
        if n == 1 {
            return self.points[0];
        }

        let segments = self.segment_count();
        let clamped_t = raw_t.clamp(0.0, segments as f32);
        let seg_idx = (clamped_t.floor() as usize).min(segments - 1);
        let local_s = (clamped_t - seg_idx as f32).clamp(0.0, 1.0);

        let (p0, p1, p2, p3) = if self.closed {
            let i0 = (seg_idx + n - 1) % n;
            let i1 = seg_idx % n;
            let i2 = (seg_idx + 1) % n;
            let i3 = (seg_idx + 2) % n;
            (
                self.points[i0],
                self.points[i1],
                self.points[i2],
                self.points[i3],
            )
        } else {
            let p1 = self.points[seg_idx];
            let p2 = self.points[seg_idx + 1];
            let p0 = if seg_idx == 0 {
                p1 + (p1 - p2)
            } else {
                self.points[seg_idx - 1]
            };
            let p3 = if seg_idx + 2 < n {
                self.points[seg_idx + 2]
            } else {
                p2 + (p2 - p1)
            };
            (p0, p1, p2, p3)
        };

        eval_centripetal_segment(p0, p1, p2, p3, local_s)
    }
}

/// How a [`CameraShot`] determines its aim point at each moment along its rail.
#[derive(Clone, Debug, PartialEq)]
pub enum CameraTarget {
    /// Aim continuously at a stationary world-space position.
    Fixed(Vec3),
    /// Aim at a synchronized point travelling along a second [`CameraRail`].
    FollowRail(CameraRail),
    /// Aim a fixed world-space distance ahead along the camera rail's forward tangent.
    LookAhead(f32),
}

/// A timed cinematic camera move along a [`CameraRail`] with animated FoV and DoF focus.
#[derive(Clone, Debug, PartialEq)]
pub struct CameraShot {
    /// Human-readable label for this shot.
    pub name: String,
    /// Timeline start time in seconds.
    pub start: f32,
    /// Timeline end time in seconds.
    pub end: f32,
    /// 3D spline rail travelled by the camera eye.
    pub rail: CameraRail,
    /// Aiming strategy for the camera during this shot.
    pub target: CameraTarget,
    /// Vertical field of view at the start of the shot, in degrees.
    pub fov_start_deg: f32,
    /// Vertical field of view at the end of the shot, in degrees.
    pub fov_end_deg: f32,
    /// Optional manual depth-of-field focus distance in world units.
    ///
    /// When `None`, auto-focuses on `camera.distance` to the evaluated aim target.
    pub focus_distance: Option<f32>,
    /// Easing curve applied to normalized shot progress.
    pub ease: Ease,
}

impl CameraShot {
    /// Evaluates the camera pose and depth-of-field focus distance at `time` (seconds).
    ///
    /// Returns `(camera, focus_distance)` where `camera` is constructed via
    /// [`OrbitCamera::looking`] with `fov_y` interpolated in radians.
    pub fn evaluate(&self, time: f32) -> (OrbitCamera, f32) {
        let span = self.end - self.start;
        let raw_u = if !time.is_finite() {
            0.0
        } else if span <= KNOT_EPSILON {
            if time >= self.end {
                1.0
            } else {
                0.0
            }
        } else {
            ((time - self.start) / span).clamp(0.0, 1.0)
        };

        let u = apply_ease(self.ease, raw_u);
        let eye = self.rail.sample_position(u);
        let aim = match &self.target {
            CameraTarget::Fixed(point) => *point,
            CameraTarget::FollowRail(target_rail) => target_rail.sample_position(u),
            CameraTarget::LookAhead(dist) => {
                let d = if dist.is_finite() && dist.abs() >= 1e-4 {
                    *dist
                } else {
                    1.0
                };
                eye + self.rail.sample_tangent(u) * d
            }
        };

        let mut camera = OrbitCamera::looking(eye, aim);
        let fov_start = if self.fov_start_deg.is_finite() {
            self.fov_start_deg
        } else {
            45.0
        };
        let fov_end = if self.fov_end_deg.is_finite() {
            self.fov_end_deg
        } else {
            fov_start
        };
        let fov_deg = (fov_start + (fov_end - fov_start) * u).clamp(1.0, 175.0);
        camera.fov_y = fov_deg.to_radians();

        let focus_distance = match self.focus_distance {
            Some(manual) if manual.is_finite() && manual > 0.0 => manual,
            _ => camera.distance,
        };

        (camera, focus_distance)
    }
}

/// A single keyframe on a [`ScalarTrack`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScalarKey {
    /// Timestamp of the keyframe in seconds.
    pub time: f32,
    /// Scalar value at [`Self::time`].
    pub value: f32,
    /// Easing mode used between this keyframe and the following keyframe.
    pub ease: Ease,
}

/// A named keyframed scalar parameter curve evaluated over timeline seconds.
///
/// Well-known track names automatically applied by [`Sequencer::apply_to_scene`]:
/// - `"exposure"` ([`TRACK_EXPOSURE`]): sets [`Scene3d::exposure`].
/// - `"fog_density"` ([`TRACK_FOG_DENSITY`]): sets [`Fog::density`] on [`Scene3d::fog`].
/// - `"ssr_strength"` ([`TRACK_SSR_STRENGTH`]): sets [`Scene3d::ssr_strength`].
/// - `"dof_aperture"` ([`TRACK_DOF_APERTURE`]): sets [`PostProcess::dof_aperture`](crate::PostProcess::dof_aperture).
/// - `"light_intensity"` ([`TRACK_LIGHT_INTENSITY`]): sets [`Light::intensity`](crate::Light::intensity) on [`Scene3d::light`].
#[derive(Clone, Debug, PartialEq)]
pub struct ScalarTrack {
    /// Track parameter name (for example `"exposure"` or `"fog_density"`).
    pub name: String,
    keys: Vec<ScalarKey>,
}

impl ScalarTrack {
    /// Creates an empty scalar track with the given `name`.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            keys: Vec::new(),
        }
    }

    /// Inserts a keyframe, keeping keys sorted by ascending `time`.
    ///
    /// Replaces an existing keyframe if one already exists within `1e-6` seconds.
    /// Non-finite timestamps or values are ignored.
    pub fn add_key(&mut self, time: f32, value: f32, ease: Ease) {
        if !time.is_finite() || !value.is_finite() {
            return;
        }
        let key = ScalarKey { time, value, ease };
        let idx = self.keys.partition_point(|k| k.time < time);
        if idx < self.keys.len() && (self.keys[idx].time - time).abs() <= KNOT_EPSILON {
            self.keys[idx] = key;
        } else if idx > 0 && (self.keys[idx - 1].time - time).abs() <= KNOT_EPSILON {
            self.keys[idx - 1] = key;
        } else {
            self.keys.insert(idx, key);
        }
    }

    /// Sorted keyframes on this track.
    pub fn keys(&self) -> &[ScalarKey] {
        &self.keys
    }

    /// Evaluates the track at `time` (seconds).
    ///
    /// Returns `0.0` if the track has no keys, holds the first key before its timestamp, holds
    /// the last key at or after its timestamp, and eases smoothly between bracketing keys.
    pub fn evaluate(&self, time: f32) -> f32 {
        if self.keys.is_empty() {
            return 0.0;
        }
        if !time.is_finite() {
            return self.keys[0].value;
        }

        let next = self.keys.partition_point(|k| k.time <= time);
        match (
            next.checked_sub(1).map(|i| self.keys[i]),
            self.keys.get(next),
        ) {
            (None, None) => 0.0,
            (None, Some(first)) => first.value,
            (Some(last), None) => last.value,
            (Some(from), Some(to)) => {
                let span = to.time - from.time;
                if span <= KNOT_EPSILON {
                    to.value
                } else {
                    let along = ((time - from.time) / span).clamp(0.0, 1.0);
                    let eased = apply_ease(from.ease, along);
                    from.value + (to.value - from.value) * eased
                }
            }
        }
    }
}

/// A named event cue fired when the [`Sequencer`] playhead crosses its timestamp.
#[derive(Clone, Debug, PartialEq)]
pub struct SequenceEvent {
    /// Timeline timestamp in seconds when this event fires.
    pub time: f32,
    /// Event name (for example `"sfx_boom"` or `"cut_title"`).
    pub name: String,
    /// Arbitrary payload text delivered alongside the event.
    pub payload: String,
}

impl SequenceEvent {
    /// Creates a new event cue at `time` seconds.
    pub fn new(time: f32, name: impl Into<String>, payload: impl Into<String>) -> Self {
        Self {
            time,
            name: name.into(),
            payload: payload.into(),
        }
    }
}

/// Complete evaluated snapshot of a [`Sequencer`] at a single moment in time.
#[derive(Clone, Debug, PartialEq)]
pub struct SequenceSample {
    /// Timeline timestamp in seconds that was evaluated.
    pub time: f32,
    /// Name of the active [`CameraShot`], if any shot covers [`Self::time`].
    pub shot_name: Option<String>,
    /// Evaluated camera from the active shot, if any.
    pub camera: Option<OrbitCamera>,
    /// Evaluated depth-of-field focus distance from the active shot, if any.
    pub focus_distance: Option<f32>,
    /// Evaluated scalar values for every registered [`ScalarTrack`], keyed by track name.
    pub scalars: BTreeMap<String, f32>,
}

/// Master timeline coordinating multi-shot camera rails, scalar parameter tracks, and event cues.
#[derive(Clone, Debug, PartialEq)]
pub struct Sequencer {
    /// Total duration of the sequence in seconds.
    pub duration: f32,
    /// Whether playback wraps seamlessly to `0.0` upon reaching [`Self::duration`].
    pub looping: bool,
    /// Playback speed multiplier (`1.0` = real-time).
    pub speed: f32,
    /// Whether [`Self::step`] advances the playhead.
    pub playing: bool,
    time: f32,
    fired_start_cues: bool,
    camera_cut: bool,
    shots: Vec<CameraShot>,
    events: Vec<SequenceEvent>,
    scalar_tracks: Vec<ScalarTrack>,
}

impl Sequencer {
    /// Creates a paused, non-looping sequencer of `duration` seconds at `time = 0.0`.
    pub fn new(duration: f32) -> Self {
        let safe_duration = if duration.is_finite() {
            duration.max(0.0)
        } else {
            0.0
        };
        Self {
            duration: safe_duration,
            looping: false,
            speed: 1.0,
            playing: false,
            time: 0.0,
            fired_start_cues: false,
            camera_cut: false,
            shots: Vec::new(),
            events: Vec::new(),
            scalar_tracks: Vec::new(),
        }
    }

    /// Adds a [`CameraShot`] to the timeline, keeping shots ordered by ascending start time.
    pub fn add_shot(&mut self, shot: CameraShot) {
        let idx = self.shots.partition_point(|s| s.start <= shot.start);
        self.shots.insert(idx, shot);
    }

    /// Adds a [`SequenceEvent`] cue, keeping events ordered by ascending timestamp.
    ///
    /// Events with non-finite timestamps are ignored.
    pub fn add_event(&mut self, event: SequenceEvent) {
        if !event.time.is_finite() {
            return;
        }
        let idx = self.events.partition_point(|e| e.time <= event.time);
        self.events.insert(idx, event);
    }

    /// Adds or replaces a [`ScalarTrack`] with the same name.
    pub fn add_scalar_track(&mut self, track: ScalarTrack) {
        if let Some(existing) = self
            .scalar_tracks
            .iter_mut()
            .find(|existing| existing.name == track.name)
        {
            *existing = track;
        } else {
            self.scalar_tracks.push(track);
        }
    }

    /// All registered camera shots in start-time order.
    pub fn shots(&self) -> &[CameraShot] {
        &self.shots
    }

    /// All registered event cues in chronological order.
    pub fn events(&self) -> &[SequenceEvent] {
        &self.events
    }

    /// All registered scalar parameter tracks.
    pub fn scalar_tracks(&self) -> &[ScalarTrack] {
        &self.scalar_tracks
    }

    /// Current playhead time in seconds.
    pub fn time(&self) -> f32 {
        self.time
    }

    /// Returns `true` if the most recent [`Self::step`], [`Self::seek`], or [`Self::reset`]
    /// crossed a shot boundary or wrapped around a loop.
    pub fn is_camera_cut(&self) -> bool {
        self.camera_cut
    }

    fn active_shot_index(&self, eval_time: f32) -> Option<usize> {
        self.shots
            .iter()
            .enumerate()
            .rev()
            .find(|(_, shot)| shot.start <= eval_time && eval_time < shot.end)
            .or_else(|| {
                self.shots
                    .iter()
                    .enumerate()
                    .rev()
                    .find(|(_, shot)| shot.start <= eval_time && eval_time <= shot.end)
            })
            .map(|(idx, _)| idx)
    }

    /// Moves the playhead to `time` seconds, clamped to `0.0..=self.duration`.
    ///
    /// Seeking to `0.0` re-arms cues scheduled at `t == 0.0` for the next [`Self::step`].
    pub fn seek(&mut self, time: f32) {
        let max_time = if self.duration.is_finite() {
            self.duration.max(0.0)
        } else {
            0.0
        };
        let clamped = if time.is_finite() {
            time.clamp(0.0, max_time)
        } else {
            0.0
        };
        let prev_shot = self.active_shot_index(self.time);
        let next_shot = self.active_shot_index(clamped);
        self.camera_cut = prev_shot != next_shot;
        self.time = clamped;
        self.fired_start_cues = clamped > 0.0;
    }

    /// Begins or resumes playback.
    pub fn play(&mut self) {
        self.playing = true;
    }

    /// Pauses playback at the current playhead time.
    pub fn pause(&mut self) {
        self.playing = false;
    }

    /// Rewinds the playhead to `0.0`, re-arms start cues, and pauses playback.
    pub fn reset(&mut self) {
        self.camera_cut = self.time > 0.0;
        self.time = 0.0;
        self.fired_start_cues = false;
        self.playing = false;
    }

    /// Evaluates the active camera shot, focus distance, and all non-empty scalar tracks at `time`.
    ///
    /// At an exact cut boundary where one shot ends and another begins (`shot_a.end == shot_b.start`),
    /// the newly starting shot takes precedence.
    pub fn evaluate(&self, time: f32) -> SequenceSample {
        let eval_time = if time.is_finite() { time } else { 0.0 };

        let active_shot = self
            .active_shot_index(eval_time)
            .and_then(|idx| self.shots.get(idx));

        let (shot_name, camera, focus_distance) = match active_shot {
            Some(shot) => {
                let (cam, focus) = shot.evaluate(eval_time);
                (Some(shot.name.clone()), Some(cam), Some(focus))
            }
            None => (None, None, None),
        };

        let mut scalars = BTreeMap::new();
        for track in &self.scalar_tracks {
            if !track.keys.is_empty() {
                scalars.insert(track.name.clone(), track.evaluate(eval_time));
            }
        }

        SequenceSample {
            time: eval_time,
            shot_name,
            camera,
            focus_distance,
            scalars,
        }
    }

    /// Advances playback by `dt * self.speed` seconds when [`Self::playing`] is `true`.
    ///
    /// Returns every [`SequenceEvent`] crossed during the step in exact chronological order,
    /// including cues placed at `t == 0.0` on the first tick from `0.0` and cues crossed across
    /// loop wrap-around without double-firing or dropping boundary events.
    pub fn step(&mut self, dt: f32) -> Vec<SequenceEvent> {
        if !self.playing
            || !dt.is_finite()
            || dt <= 0.0
            || !self.speed.is_finite()
            || self.speed <= 0.0
        {
            self.camera_cut = false;
            return Vec::new();
        }

        let prev_shot = self.active_shot_index(self.time);
        let mut fired = Vec::new();
        let duration = if self.duration.is_finite() {
            self.duration.max(0.0)
        } else {
            0.0
        };

        if duration <= 0.0 {
            if !self.fired_start_cues {
                self.collect_events_at_zero(&mut fired);
                self.fired_start_cues = true;
            }
            self.time = 0.0;
            self.camera_cut = false;
            return fired;
        }

        if !self.fired_start_cues && self.time <= 0.0 {
            self.collect_events_at_zero(&mut fired);
            self.fired_start_cues = true;
        }

        let mut remaining = dt * self.speed;
        let mut cursor = self.time.clamp(0.0, duration);
        let mut wraps = 0usize;

        while remaining > 0.0 {
            let to_end = (duration - cursor).max(0.0);
            if remaining < to_end {
                let next = cursor + remaining;
                self.collect_events_after_to(cursor, next, &mut fired);
                cursor = next;
                remaining = 0.0;
            } else {
                self.collect_events_after_to(cursor, duration, &mut fired);
                remaining -= to_end;
                if self.looping {
                    cursor = 0.0;
                    wraps += 1;
                    if remaining > 0.0 {
                        self.collect_events_at_zero(&mut fired);
                        if wraps >= MAX_LOOP_WRAPS_PER_STEP {
                            cursor = remaining.rem_euclid(duration);
                            remaining = 0.0;
                        }
                    } else {
                        // Landed exactly on the loop seam: arm t == 0.0 cues for the next tick.
                        self.fired_start_cues = false;
                        break;
                    }
                } else {
                    cursor = duration;
                    remaining = 0.0;
                }
            }
        }

        self.time = cursor;
        let next_shot = self.active_shot_index(self.time);
        self.camera_cut = wraps > 0 || prev_shot != next_shot;
        fired
    }

    /// Evaluates the sequence at [`Self::time`] and applies camera, DoF focus, and known scalar
    /// parameter tracks directly onto `scene`.
    ///
    /// Recognized scalar track names:
    /// - `"exposure"` -> [`Scene3d::exposure`]
    /// - `"fog_density"` -> [`Fog::density`] (enables default [`Fog`] if `scene.fog` is `None`)
    /// - `"ssr_strength"` -> [`Scene3d::ssr_strength`] (clamped to `0.0..=1.0`)
    /// - `"dof_aperture"` -> [`PostProcess::dof_aperture`](crate::PostProcess::dof_aperture)
    /// - `"light_intensity"` -> [`Light::intensity`](crate::Light::intensity)
    pub fn apply_to_scene(&self, scene: &mut Scene3d) {
        let sample = self.evaluate(self.time);
        if let Some(mut camera) = sample.camera {
            camera.fit = scene.camera.fit;
            scene.camera = camera;
            scene.camera_cut = self.camera_cut;
        }
        if let Some(focus_distance) = sample.focus_distance {
            scene.post.dof_focus_distance = focus_distance;
        }
        for (name, value) in &sample.scalars {
            if !value.is_finite() {
                continue;
            }
            match name.as_str() {
                TRACK_EXPOSURE => scene.exposure = *value,
                TRACK_FOG_DENSITY => {
                    scene.fog.get_or_insert_with(Fog::default).density = value.max(0.0);
                }
                TRACK_SSR_STRENGTH => scene.ssr_strength = value.clamp(0.0, 1.0),
                TRACK_DOF_APERTURE => scene.post.dof_aperture = value.max(0.0),
                TRACK_LIGHT_INTENSITY => scene.light.intensity = value.max(0.0),
                _ => {}
            }
        }
    }

    fn collect_events_at_zero(&self, out: &mut Vec<SequenceEvent>) {
        for event in &self.events {
            if event.time == 0.0 {
                out.push(event.clone());
            } else if event.time > 0.0 {
                break;
            }
        }
    }

    fn collect_events_after_to(&self, after: f32, up_to: f32, out: &mut Vec<SequenceEvent>) {
        if up_to <= after {
            return;
        }
        let start_idx = self.events.partition_point(|e| e.time <= after);
        for event in &self.events[start_idx..] {
            if event.time <= up_to {
                out.push(event.clone());
            } else {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx_eq(a: f32, b: f32, eps: f32) -> bool {
        (a - b).abs() <= eps
    }

    fn arc_distance(rail: &CameraRail, u_start: f32, u_end: f32, steps: usize) -> f32 {
        let mut total = 0.0_f32;
        let mut prev = rail.sample_position(u_start);
        for i in 1..=steps {
            let frac = i as f32 / steps as f32;
            let u = u_start + (u_end - u_start) * frac;
            let next = rail.sample_position(u);
            total += (next - prev).length();
            prev = next;
        }
        total
    }

    #[test]
    fn camera_rail_passes_through_endpoints_and_handles_degenerate_counts() {
        // 0 points
        let empty = CameraRail::new(Vec::new(), false);
        assert_eq!(empty.total_length(), 0.0);
        assert_eq!(empty.sample_position(0.5), Vec3::ZERO);
        assert!(empty.sample_tangent(0.5).is_finite());

        // 1 point
        let single = CameraRail::new(vec![Vec3::new(1.0, 2.0, 3.0)], true);
        assert_eq!(single.total_length(), 0.0);
        assert_eq!(single.sample_position(0.0), Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(single.sample_position(1.0), Vec3::new(1.0, 2.0, 3.0));
        assert!(single.sample_tangent(0.5).is_finite());

        // 2 points
        let line = CameraRail::new(vec![Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0)], false);
        assert!(approx_eq(line.total_length(), 10.0, 1e-3));
        assert!((line.sample_position(0.0) - Vec3::ZERO).length() < 1e-5);
        assert!((line.sample_position(0.5) - Vec3::new(5.0, 0.0, 0.0)).length() < 1e-4);
        assert!((line.sample_position(1.0) - Vec3::new(10.0, 0.0, 0.0)).length() < 1e-5);
        assert!((line.sample_tangent(0.5) - Vec3::X).length() < 1e-4);

        // 4 points open spline
        let pts = vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(2.0, 3.0, -1.0),
            Vec3::new(6.0, 1.0, -4.0),
            Vec3::new(10.0, 4.0, -2.0),
        ];
        let rail = CameraRail::new(pts.clone(), false);
        assert!(!rail.is_closed());
        assert_eq!(rail.points().len(), 4);
        assert!((rail.sample_position(0.0) - pts[0]).length() < 1e-5);
        assert!((rail.sample_position(1.0) - pts[3]).length() < 1e-5);
        assert!(rail.total_length() > (pts[3] - pts[0]).length());

        // Interior samples remain finite and smooth (no spikes or NaNs).
        let mut prev = rail.sample_position(0.0);
        for i in 1..=20 {
            let u = i as f32 / 20.0;
            let p = rail.sample_position(u);
            let tan = rail.sample_tangent(u);
            assert!(p.is_finite());
            assert!(tan.is_finite());
            assert!(approx_eq(tan.length(), 1.0, 1e-3));
            assert!((p - prev).length() < rail.total_length() * 0.15);
            prev = p;
        }
    }

    #[test]
    fn camera_rail_closed_loop_is_seamless_and_uniform_speed() {
        // Unevenly spaced closed loop.
        let loop_pts = vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.5, 0.2, 0.0),
            Vec3::new(8.0, 1.0, 2.0),
            Vec3::new(7.5, 0.5, 9.0),
            Vec3::new(-1.0, 0.0, 6.0),
        ];
        let closed_rail = CameraRail::new(loop_pts.clone(), true);
        assert!(closed_rail.is_closed());
        let p_start = closed_rail.sample_position(0.0);
        let p_end = closed_rail.sample_position(1.0);
        assert!((p_start - loop_pts[0]).length() < 1e-5);
        assert!((p_start - p_end).length() < 1e-4);

        let t_start = closed_rail.sample_tangent(0.0);
        let t_end = closed_rail.sample_tangent(1.0);
        assert!(t_start.dot(t_end) > 0.99);

        // Open rail with strongly uneven knot spacing: verify constant arc-length speed.
        let uneven = CameraRail::new(
            vec![
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(0.4, 0.1, 0.0),
                Vec3::new(1.2, 1.5, 0.0),
                Vec3::new(14.0, 1.8, 0.0),
            ],
            false,
        );
        let d_first_quarter = arc_distance(&uneven, 0.0, 0.25, 128);
        let d_third_quarter = arc_distance(&uneven, 0.5, 0.75, 128);
        let rel_diff = (d_first_quarter - d_third_quarter).abs() / d_first_quarter.max(1e-6);
        assert!(
            rel_diff < 0.05,
            "expected uniform arc-length speed (<5% diff), got d1={d_first_quarter}, d2={d_third_quarter}, rel={rel_diff}"
        );
    }

    #[test]
    fn camera_shot_targets_fov_and_autofocus() {
        let eye_rail = CameraRail::new(
            vec![
                Vec3::new(0.0, 2.0, 10.0),
                Vec3::new(5.0, 2.5, 8.0),
                Vec3::new(10.0, 2.0, 10.0),
            ],
            false,
        );

        // 1. Fixed target with auto-focus and linear FoV zoom.
        let fixed_shot = CameraShot {
            name: "fixed".into(),
            start: 0.0,
            end: 4.0,
            rail: eye_rail.clone(),
            target: CameraTarget::Fixed(Vec3::ZERO),
            fov_start_deg: 60.0,
            fov_end_deg: 30.0,
            focus_distance: None,
            ease: Ease::Linear,
        };
        let (cam_mid, focus_mid) = fixed_shot.evaluate(2.0);
        assert!(cam_mid.eye().is_finite());
        assert!(cam_mid.target.is_finite());
        assert!(approx_eq(cam_mid.fov_y, 45.0_f32.to_radians(), 1e-4));
        assert!(approx_eq(focus_mid, cam_mid.distance, 1e-5));
        assert!((cam_mid.target - Vec3::ZERO).length() < 1e-4);

        // 2. FollowRail target with manual focus override.
        let target_rail = CameraRail::new(
            vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0)],
            false,
        );
        let follow_shot = CameraShot {
            name: "follow".into(),
            start: 0.0,
            end: 2.0,
            rail: eye_rail.clone(),
            target: CameraTarget::FollowRail(target_rail),
            fov_start_deg: 40.0,
            fov_end_deg: 50.0,
            focus_distance: Some(7.5),
            ease: Ease::Smooth,
        };
        let (cam_follow, focus_follow) = follow_shot.evaluate(1.0);
        assert!(cam_follow.eye().is_finite());
        assert!(approx_eq(focus_follow, 7.5, 1e-5));
        assert!((cam_follow.target - Vec3::new(5.0, 0.0, 0.0)).length() < 0.2);

        // 3. LookAhead target aims ahead along the rail tangent.
        let straight_rail = CameraRail::new(
            vec![Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 1.0, -20.0)],
            false,
        );
        let look_ahead_shot = CameraShot {
            name: "chase".into(),
            start: 0.0,
            end: 2.0,
            rail: straight_rail,
            target: CameraTarget::LookAhead(6.0),
            fov_start_deg: 50.0,
            fov_end_deg: 50.0,
            focus_distance: None,
            ease: Ease::Linear,
        };
        let (cam_chase, focus_chase) = look_ahead_shot.evaluate(1.0);
        assert!((cam_chase.eye() - Vec3::new(0.0, 1.0, -10.0)).length() < 1e-4);
        assert!((cam_chase.target - Vec3::new(0.0, 1.0, -16.0)).length() < 1e-4);
        assert!(approx_eq(focus_chase, 6.0, 1e-4));
    }

    #[test]
    fn scalar_track_holds_endpoints_and_eases() {
        let mut track = ScalarTrack::new(TRACK_EXPOSURE);
        assert_eq!(track.evaluate(1.0), 0.0);

        // Insert out of order to verify sorting.
        track.add_key(3.0, 2.0, Ease::Hold);
        track.add_key(1.0, 0.0, Ease::Smooth);
        track.add_key(5.0, 4.0, Ease::Linear);

        assert_eq!(track.keys().len(), 3);
        assert_eq!(track.evaluate(-1.0), 0.0);
        assert_eq!(track.evaluate(0.5), 0.0);
        assert_eq!(track.evaluate(1.0), 0.0);

        // Smooth ease-in-out starts slowly before midpoint and passes midpoint at 1.0.
        let early = track.evaluate(1.4);
        assert!(early > 0.0 && early < 0.4, "smooth starts slow: {early}");
        assert!(approx_eq(track.evaluate(2.0), 1.0, 1e-2));

        // Hold stays at 2.0 until t == 5.0.
        assert_eq!(track.evaluate(3.0), 2.0);
        assert_eq!(track.evaluate(4.99), 2.0);
        assert_eq!(track.evaluate(5.0), 4.0);
        assert_eq!(track.evaluate(10.0), 4.0);
    }

    #[test]
    fn sequencer_step_fires_events_across_steps_and_loop_wrap() {
        let mut seq = Sequencer::new(2.0);
        seq.add_event(SequenceEvent::new(2.0, "end", "fin"));
        seq.add_event(SequenceEvent::new(0.0, "start", "go"));
        seq.add_event(SequenceEvent::new(1.0, "mid", "half"));

        // Paused sequencer does not advance or fire cues.
        assert!(seq.step(0.5).is_empty());
        assert_eq!(seq.time(), 0.0);

        // Non-looping multi-step traversal.
        seq.play();
        let e1: Vec<String> = seq.step(0.5).into_iter().map(|e| e.name).collect();
        assert_eq!(e1, vec!["start"]);
        let e2: Vec<String> = seq.step(0.5).into_iter().map(|e| e.name).collect();
        assert_eq!(e2, vec!["mid"]);
        let e3: Vec<String> = seq.step(0.5).into_iter().map(|e| e.name).collect();
        assert!(e3.is_empty());
        let e4: Vec<String> = seq.step(0.5).into_iter().map(|e| e.name).collect();
        assert_eq!(e4, vec!["end"]);
        // Past end does not double-fire.
        assert!(seq.step(1.0).is_empty());
        assert_eq!(seq.time(), 2.0);

        // Single large step from reset fires every event in chronological order.
        seq.reset();
        assert_eq!(seq.time(), 0.0);
        assert!(!seq.playing);
        seq.play();
        let all_once: Vec<String> = seq.step(5.0).into_iter().map(|e| e.name).collect();
        assert_eq!(all_once, vec!["start", "mid", "end"]);

        // Looping wrap-around across uneven steps without double-firing or dropping boundary cues.
        seq.reset();
        seq.looping = true;
        seq.play();
        let w1: Vec<String> = seq.step(0.75).into_iter().map(|e| e.name).collect();
        assert_eq!(w1, vec!["start"]);
        let w2: Vec<String> = seq.step(0.75).into_iter().map(|e| e.name).collect();
        assert_eq!(w2, vec!["mid"]);
        let w3: Vec<String> = seq.step(0.75).into_iter().map(|e| e.name).collect();
        assert_eq!(w3, vec!["end", "start"]);
        assert!(approx_eq(seq.time(), 0.25, 1e-5));
        let w4: Vec<String> = seq.step(0.75).into_iter().map(|e| e.name).collect();
        assert_eq!(w4, vec!["mid"]);

        // Looping landing exactly on duration wraps to 0.0 and fires start on the next step.
        seq.reset();
        seq.looping = true;
        seq.play();
        let exact_lap: Vec<String> = seq.step(2.0).into_iter().map(|e| e.name).collect();
        assert_eq!(exact_lap, vec!["start", "mid", "end"]);
        assert_eq!(seq.time(), 0.0);
        let next_tick: Vec<String> = seq.step(0.5).into_iter().map(|e| e.name).collect();
        assert_eq!(next_tick, vec!["start"]);
    }

    #[test]
    fn sequencer_apply_to_scene_updates_camera_dof_and_scalar_tracks() {
        let mut seq = Sequencer::new(4.0);

        let shot_a = CameraShot {
            name: "intro".into(),
            start: 0.0,
            end: 2.0,
            rail: CameraRail::new(
                vec![Vec3::new(0.0, 2.0, 8.0), Vec3::new(4.0, 2.0, 8.0)],
                false,
            ),
            target: CameraTarget::Fixed(Vec3::ZERO),
            fov_start_deg: 55.0,
            fov_end_deg: 45.0,
            focus_distance: Some(6.5),
            ease: Ease::Linear,
        };
        let shot_b = CameraShot {
            name: "closeup".into(),
            start: 2.0,
            end: 4.0,
            rail: CameraRail::new(
                vec![Vec3::new(0.0, 1.0, 3.0), Vec3::new(0.0, 1.0, 2.0)],
                false,
            ),
            target: CameraTarget::Fixed(Vec3::new(0.0, 1.0, 0.0)),
            fov_start_deg: 35.0,
            fov_end_deg: 35.0,
            focus_distance: None,
            ease: Ease::Linear,
        };
        seq.add_shot(shot_a);
        seq.add_shot(shot_b);

        let mut exposure = ScalarTrack::new(TRACK_EXPOSURE);
        exposure.add_key(0.0, -0.5, Ease::Linear);
        exposure.add_key(4.0, 1.5, Ease::Linear);
        seq.add_scalar_track(exposure);

        let mut fog = ScalarTrack::new(TRACK_FOG_DENSITY);
        fog.add_key(0.0, 0.02, Ease::Linear);
        fog.add_key(4.0, 0.10, Ease::Linear);
        seq.add_scalar_track(fog);

        let mut ssr = ScalarTrack::new(TRACK_SSR_STRENGTH);
        ssr.add_key(0.0, 0.2, Ease::Linear);
        ssr.add_key(4.0, 1.0, Ease::Linear);
        seq.add_scalar_track(ssr);

        let mut dof_aperture = ScalarTrack::new(TRACK_DOF_APERTURE);
        dof_aperture.add_key(0.0, 0.1, Ease::Linear);
        dof_aperture.add_key(4.0, 0.9, Ease::Linear);
        seq.add_scalar_track(dof_aperture);

        let mut light_intensity = ScalarTrack::new(TRACK_LIGHT_INTENSITY);
        light_intensity.add_key(0.0, 0.4, Ease::Linear);
        light_intensity.add_key(4.0, 2.0, Ease::Linear);
        seq.add_scalar_track(light_intensity);

        // Evaluate at t = 1.0 (middle of shot_a).
        seq.seek(1.0);
        let sample_a = seq.evaluate(seq.time());
        assert_eq!(sample_a.shot_name.as_deref(), Some("intro"));

        let mut scene = Scene3d::default();
        assert!(scene.fog.is_none());
        seq.apply_to_scene(&mut scene);

        assert!((scene.camera.eye() - Vec3::new(2.0, 2.0, 8.0)).length() < 1e-4);
        assert!(approx_eq(scene.camera.fov_y, 50.0_f32.to_radians(), 1e-4));
        assert!(approx_eq(scene.post.dof_focus_distance, 6.5, 1e-4));
        assert!(approx_eq(scene.exposure, 0.0, 1e-4));
        assert!(approx_eq(
            scene.fog.expect("fog populated").density,
            0.04,
            1e-4
        ));
        assert!(approx_eq(scene.ssr_strength, 0.4, 1e-4));
        assert!(approx_eq(scene.post.dof_aperture, 0.3, 1e-4));
        assert!(approx_eq(scene.light.intensity, 0.8, 1e-4));

        // Cut boundary at t = 2.0 switches cleanly to shot_b and auto-focuses on distance 3.0.
        seq.seek(2.0);
        let sample_b = seq.evaluate(seq.time());
        assert_eq!(sample_b.shot_name.as_deref(), Some("closeup"));
        seq.apply_to_scene(&mut scene);
        assert!((scene.camera.eye() - Vec3::new(0.0, 1.0, 3.0)).length() < 1e-4);
        assert!(approx_eq(scene.post.dof_focus_distance, 3.0, 1e-4));
        assert!(approx_eq(scene.exposure, 0.5, 1e-4));
        assert!(approx_eq(scene.fog.unwrap().density, 0.06, 1e-4));
        assert!(approx_eq(scene.ssr_strength, 0.6, 1e-4));
        assert!(approx_eq(scene.post.dof_aperture, 0.5, 1e-4));
        assert!(approx_eq(scene.light.intensity, 1.2, 1e-4));
    }

    #[test]
    fn empty_scalar_tracks_do_not_zero_scene_parameters_or_spawn_fog() {
        // Regression test for 252-8: empty tracks with no keyframes must not overwrite scene state.
        let mut seq = Sequencer::new(2.0);
        seq.add_scalar_track(ScalarTrack::new(TRACK_LIGHT_INTENSITY));
        seq.add_scalar_track(ScalarTrack::new(TRACK_FOG_DENSITY));
        seq.add_scalar_track(ScalarTrack::new(TRACK_EXPOSURE));

        let sample = seq.evaluate(0.5);
        assert!(sample.scalars.is_empty());

        let mut scene = Scene3d::default();
        scene.light.intensity = 1.75;
        scene.exposure = 0.5;
        assert!(scene.fog.is_none());

        seq.apply_to_scene(&mut scene);
        assert!(approx_eq(scene.light.intensity, 1.75, 1e-6));
        assert!(approx_eq(scene.exposure, 0.5, 1e-6));
        assert!(scene.fog.is_none());
    }

    #[test]
    fn sequencer_signals_camera_cut_on_shot_boundary_and_preserves_camera_fit() {
        // Regression test for 252-9 & 252-11: crossing between shots sets scene.camera_cut = true
        // for the cut frame and false on subsequent in-shot frames, while preserving camera.fit.
        let mut seq = Sequencer::new(2.0);
        seq.add_shot(CameraShot {
            name: "shot_a".into(),
            start: 0.0,
            end: 1.0,
            rail: CameraRail::new(
                vec![Vec3::new(0.0, 1.0, 5.0), Vec3::new(1.0, 1.0, 5.0)],
                false,
            ),
            target: CameraTarget::Fixed(Vec3::ZERO),
            fov_start_deg: 45.0,
            fov_end_deg: 45.0,
            focus_distance: None,
            ease: Ease::Linear,
        });
        seq.add_shot(CameraShot {
            name: "shot_b".into(),
            start: 1.0,
            end: 2.0,
            rail: CameraRail::new(
                vec![Vec3::new(0.0, 2.0, -4.0), Vec3::new(-1.0, 2.0, -4.0)],
                false,
            ),
            target: CameraTarget::Fixed(Vec3::ZERO),
            fov_start_deg: 35.0,
            fov_end_deg: 35.0,
            focus_distance: None,
            ease: Ease::Linear,
        });

        let mut scene = Scene3d::default();
        scene.camera.fit = 16.0 / 9.0;

        seq.play();
        seq.step(0.5);
        seq.apply_to_scene(&mut scene);
        assert!(!scene.camera_cut, "mid-shot step is not a cut");
        assert!(
            approx_eq(scene.camera.fit, 16.0 / 9.0, 1e-6),
            "camera.fit must be preserved"
        );

        // Cross into shot_b at t = 1.0.
        seq.step(0.6);
        assert!(seq.is_camera_cut(), "crossing into shot_b must flag cut");
        seq.apply_to_scene(&mut scene);
        assert!(scene.camera_cut);
        assert!(approx_eq(scene.camera.fit, 16.0 / 9.0, 1e-6));

        // Next frame inside shot_b clears camera_cut.
        seq.step(0.1);
        assert!(!seq.is_camera_cut());
        seq.apply_to_scene(&mut scene);
        assert!(!scene.camera_cut);
        assert!(approx_eq(scene.camera.fit, 16.0 / 9.0, 1e-6));
    }
}
