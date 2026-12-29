//! Frame-accurate timing, exposure sheets (1s/2s/3s), hit-stops, time-remapping,
//! and sakuga easing curves.
//!
//! Everything in this module is purely deterministic, free of wall-clock
//! dependencies, and guards against `NaN`/infinite floating-point inputs so
//! headless renders and interactive playback remain bit-reproducible.

use crate::math::{clamp01, lerp, Transform2d, Vec2};
use serde::{Deserialize, Serialize};
use std::f64::consts::TAU;

/// Rational frame rate (`numerator / denominator` frames per second).
///
/// Using an exact rational ratio avoids cumulative drift on NTSC broadcast rates
/// such as `24000 / 1001` (`23.976` fps) as well as standard integer anime and
/// display rates (`24`, `30`, `60` fps). Both components are guaranteed non-zero
/// when created through constructors or constants.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameRate {
    numerator: u32,
    denominator: u32,
}

impl Default for FrameRate {
    fn default() -> Self {
        Self::FPS_24
    }
}

impl FrameRate {
    /// Classic theatrical and TV anime base rate (`24 / 1` fps).
    pub const FPS_24: Self = Self {
        numerator: 24,
        denominator: 1,
    };

    /// Standard 30 fps (`30 / 1`).
    pub const FPS_30: Self = Self {
        numerator: 30,
        denominator: 1,
    };

    /// High-frame-rate 60 fps (`60 / 1`).
    pub const FPS_60: Self = Self {
        numerator: 60,
        denominator: 1,
    };

    /// NTSC film-pulldown anime broadcast rate (`24000 / 1001` ≈ `23.976` fps).
    pub const FPS_23_976: Self = Self {
        numerator: 24_000,
        denominator: 1_001,
    };

    /// Construct a rational frame rate `numerator / denominator`.
    ///
    /// Returns `None` if either `numerator` or `denominator` is zero.
    #[inline]
    pub const fn new(numerator: u32, denominator: u32) -> Option<Self> {
        if numerator == 0 || denominator == 0 {
            None
        } else {
            Some(Self {
                numerator,
                denominator,
            })
        }
    }

    /// Numerator of the rational frame rate.
    #[inline]
    pub const fn numerator(self) -> u32 {
        self.numerator
    }

    /// Denominator of the rational frame rate.
    #[inline]
    pub const fn denominator(self) -> u32 {
        self.denominator
    }

    /// Frame rate as floating-point frames per second.
    #[inline]
    pub fn fps(self) -> f64 {
        f64::from(self.numerator.max(1)) / f64::from(self.denominator.max(1))
    }

    /// Duration of a single frame in seconds (`denominator / numerator`).
    #[inline]
    pub fn frame_duration_secs(self) -> f64 {
        f64::from(self.denominator.max(1)) / f64::from(self.numerator.max(1))
    }

    /// Convert seconds to a continuous frame position.
    ///
    /// Returns `0.0` for non-finite inputs.
    #[inline]
    pub fn secs_to_frame_f64(self, secs: f64) -> f64 {
        if !secs.is_finite() {
            return 0.0;
        }
        let num = f64::from(self.numerator.max(1));
        let den = f64::from(self.denominator.max(1));
        let scaled = (secs * num) / den;
        if scaled.is_finite() {
            scaled
        } else {
            let fallback = secs * (num / den);
            if fallback.is_finite() {
                fallback
            } else {
                0.0
            }
        }
    }

    /// Convert seconds to a discrete frame index (clamped at `0` for negative
    /// or non-finite values, saturating at `u64::MAX`).
    ///
    /// Uses a tiny relative epsilon so round-tripping [`Self::frame_to_secs`]
    /// back through [`Self::secs_to_frame`] recovers the exact frame index.
    #[inline]
    pub fn secs_to_frame(self, secs: f64) -> u64 {
        let frame_f64 = self.secs_to_frame_f64(secs);
        if !frame_f64.is_finite() || frame_f64 <= 0.0 {
            return 0;
        }
        let adjusted = frame_f64 + 1.0e-12 * frame_f64.max(1.0);
        if adjusted >= u64::MAX as f64 {
            u64::MAX
        } else {
            adjusted.floor() as u64
        }
    }

    /// Convert a discrete frame index to seconds.
    #[inline]
    pub fn frame_to_secs(self, frame: u64) -> f64 {
        let num = f64::from(self.numerator.max(1));
        let den = f64::from(self.denominator.max(1));
        (frame as f64 * den) / num
    }
}

/// Authentic anime cel-hold cadence (animating on 1s, 2s, 3s, or arbitrary N).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cadence {
    /// New drawing every timeline frame (smooth sakuga / fast camera pans).
    #[default]
    OnOnes,
    /// Hold each drawing for 2 frames (classic 12 drawings/sec on a 24fps sheet).
    OnTwos,
    /// Hold each drawing for 3 frames (deliberate weight / dialogue / 8 drawings/sec).
    OnThrees,
    /// Hold each drawing for `n` frames (values `< 1` are clamped to `1`).
    OnN(u32),
}

impl Cadence {
    /// Number of timeline frames each held drawing spans (always `>= 1`).
    #[inline]
    pub const fn step_size(self) -> u64 {
        match self {
            Self::OnOnes => 1,
            Self::OnTwos => 2,
            Self::OnThrees => 3,
            Self::OnN(n) => {
                if n == 0 {
                    1
                } else {
                    n as u64
                }
            }
        }
    }

    /// Snap a continuous frame index down to the start of its held cadence step.
    #[inline]
    pub const fn quantize(self, frame: u64) -> u64 {
        let step = self.step_size();
        (frame / step) * step
    }
}

/// Playback boundary behavior when sampling a finite-length timeline or sheet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LoopMode {
    /// Play once and clamp at the final frame.
    #[default]
    Once,
    /// Wrap continuously from the end back to frame `0`.
    Loop,
    /// Bounce smoothly forward and backward without repeating turnaround endpoints.
    PingPong,
    /// Hold the final frame indefinitely after reaching the end.
    Hold,
}

impl LoopMode {
    /// Map an unbounded timeline `frame` into `0..duration_frames`.
    ///
    /// Returns `0` when `duration_frames <= 1`.
    #[inline]
    pub const fn resolve_frame(self, frame: u64, duration_frames: u64) -> u64 {
        if duration_frames <= 1 {
            return 0;
        }
        let last = duration_frames - 1;
        match self {
            Self::Once | Self::Hold => {
                if frame < last {
                    frame
                } else {
                    last
                }
            }
            Self::Loop => frame % duration_frames,
            Self::PingPong => {
                let last_wide = last as u128;
                let period = last_wide * 2;
                let pos = (frame as u128) % period;
                if pos <= last_wide {
                    pos as u64
                } else {
                    (period - pos) as u64
                }
            }
        }
    }
}

/// A single row on an [`XSheet`], holding a cel index or a blank exposure.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExposureEntry {
    /// Cel index to display, or `None` for an empty/blank exposure.
    pub cel: Option<usize>,
    /// Number of timeline frames to hold this exposure.
    pub hold_frames: u32,
}

impl ExposureEntry {
    /// Create an exposure entry displaying `cel_index` for `hold_frames`.
    #[inline]
    pub const fn cel(cel_index: usize, hold_frames: u32) -> Self {
        Self {
            cel: Some(cel_index),
            hold_frames,
        }
    }

    /// Create a blank (empty) exposure entry lasting `hold_frames`.
    #[inline]
    pub const fn blank(hold_frames: u32) -> Self {
        Self {
            cel: None,
            hold_frames,
        }
    }
}

/// Exposure sheet (X-sheet / dope sheet) mapping timeline frames to discrete
/// cel indices with explicit per-row hold durations.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct XSheet {
    /// Ordered sequence of cel and blank exposures.
    pub entries: Vec<ExposureEntry>,
}

impl XSheet {
    /// Create an empty exposure sheet.
    #[inline]
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// Append a cel exposure holding `cel_index` for `hold_frames` frames.
    pub fn push_cel(&mut self, cel_index: usize, hold_frames: u32) -> &mut Self {
        self.entries
            .push(ExposureEntry::cel(cel_index, hold_frames));
        self
    }

    /// Append a blank (empty) exposure lasting `hold_frames` frames.
    pub fn push_blank(&mut self, hold_frames: u32) -> &mut Self {
        self.entries.push(ExposureEntry::blank(hold_frames));
        self
    }

    /// Append a pre-constructed [`ExposureEntry`].
    pub fn push_entry(&mut self, entry: ExposureEntry) -> &mut Self {
        self.entries.push(entry);
        self
    }

    /// Build an exposure sheet from a sequence of cel indices held at a uniform
    /// [`Cadence`].
    pub fn from_pattern(cels: &[usize], cadence: Cadence) -> Self {
        let hold = cadence.step_size().min(u64::from(u32::MAX)) as u32;
        let entries = cels
            .iter()
            .map(|&cel_index| ExposureEntry::cel(cel_index, hold))
            .collect();
        Self { entries }
    }

    /// Slice of all exposure entries on this sheet.
    #[inline]
    pub fn entries(&self) -> &[ExposureEntry] {
        &self.entries
    }

    /// Returns `true` if the sheet contains no entries.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Total duration of the exposure sheet in frames.
    pub fn total_frames(&self) -> u64 {
        self.entries
            .iter()
            .fold(0u64, |acc, e| acc.saturating_add(u64::from(e.hold_frames)))
    }

    /// Sample the active cel index at `frame` under `loop_mode`.
    ///
    /// Returns `None` if the sheet has zero total frames or if the resolved
    /// frame falls on a blank exposure.
    pub fn sample(&self, frame: u64, loop_mode: LoopMode) -> Option<usize> {
        let total = self.total_frames();
        if total == 0 {
            return None;
        }
        let resolved = loop_mode.resolve_frame(frame, total);
        let mut cursor: u64 = 0;
        for entry in &self.entries {
            let next = cursor.saturating_add(u64::from(entry.hold_frames));
            if resolved < next {
                return entry.cel;
            }
            cursor = next;
        }
        None
    }
}

/// Impact freeze-frame window (hit-stop) that temporarily pauses story time at
/// an impact frame while optionally adding subtle micro-vibration.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HitStop {
    /// Story frame index at which this hit-stop triggers.
    pub start_frame: u64,
    /// Number of raw playback frames to hold frozen at [`Self::start_frame`].
    pub duration_frames: u32,
    /// Optional micro-jitter amplitude (logical units) active during the freeze.
    pub micro_jitter: f32,
}

impl HitStop {
    /// Create a hit-stop starting at `start_frame` and lasting `duration_frames`.
    #[inline]
    pub const fn new(start_frame: u64, duration_frames: u32) -> Self {
        Self {
            start_frame,
            duration_frames,
            micro_jitter: 0.0,
        }
    }

    /// Builder helper setting [`Self::micro_jitter`] amplitude during the freeze.
    #[inline]
    pub const fn with_micro_jitter(mut self, micro_jitter: f32) -> Self {
        self.micro_jitter = micro_jitter;
        self
    }
}

/// Result of evaluating [`apply_hit_stops`] at a raw playback frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HitStopSample {
    /// Story frame after accounting for active and prior hit-stops.
    pub effective_frame: f64,
    /// `true` if `raw_frame` currently lies inside an active hit-stop window.
    pub frozen: bool,
    /// Normalized progress in `[0.0, 1.0]` through the active hit-stop (`0.0`
    /// when not frozen).
    pub stop_progress: f32,
    /// Active micro-jitter amplitude during the freeze (`0.0` when not frozen).
    pub micro_jitter: f32,
}

/// Apply a slice of [`HitStop`] impact freeze-frames to a continuous `raw_frame`.
///
/// Each hit-stop freezes `effective_frame` at its `start_frame` for
/// `duration_frames` raw frames, then resumes smoothly by subtracting all prior
/// freeze durations so downstream animation never teleports.
///
/// Stops may be provided in any order; already-sorted slices execute without
/// heap allocation. Non-finite `raw_frame` returns a zeroed, unfrozen sample.
pub fn apply_hit_stops(raw_frame: f64, stops: &[HitStop]) -> HitStopSample {
    if !raw_frame.is_finite() {
        return HitStopSample::default();
    }
    if stops.is_empty() {
        return HitStopSample {
            effective_frame: raw_frame,
            frozen: false,
            stop_progress: 0.0,
            micro_jitter: 0.0,
        };
    }

    let is_sorted = stops
        .windows(2)
        .all(|w| w[0].start_frame <= w[1].start_frame);
    if is_sorted {
        eval_sorted_hit_stops(raw_frame, stops)
    } else {
        let mut sorted = stops.to_vec();
        sorted.sort_by_key(|s| s.start_frame);
        eval_sorted_hit_stops(raw_frame, &sorted)
    }
}

fn eval_sorted_hit_stops(raw_frame: f64, stops: &[HitStop]) -> HitStopSample {
    let mut effective = raw_frame;
    for stop in stops {
        if stop.duration_frames == 0 {
            continue;
        }
        let trigger = stop.start_frame as f64;
        let dur = f64::from(stop.duration_frames);
        if effective < trigger {
            break;
        }
        if effective < trigger + dur {
            let progress = ((effective - trigger) / dur) as f32;
            let jitter = if stop.micro_jitter.is_finite() {
                stop.micro_jitter.max(0.0)
            } else {
                0.0
            };
            return HitStopSample {
                effective_frame: trigger,
                frozen: true,
                stop_progress: clamp01(progress),
                micro_jitter: jitter,
            };
        }
        effective -= dur;
    }

    HitStopSample {
        effective_frame: effective,
        frozen: false,
        stop_progress: 0.0,
        micro_jitter: 0.0,
    }
}

/// A piecewise playback time-scaling segment covering `[start_frame, end_frame)`
/// in raw playback frames.
///
/// Playback speed interpolates linearly from [`Self::start_scale`] to
/// [`Self::end_scale`] across the segment, enabling both constant slow-motion
/// holds (`0.25x`) and smooth speed ramps (`0.25x -> 1.0x`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TimeRemapSegment {
    /// Segment start in raw playback frames.
    pub start_frame: f64,
    /// Segment end in raw playback frames (`>= start_frame`).
    pub end_frame: f64,
    /// Story-frames-per-raw-frame multiplier at [`Self::start_frame`] (`>= 0.0`).
    pub start_scale: f64,
    /// Story-frames-per-raw-frame multiplier at [`Self::end_frame`] (`>= 0.0`).
    pub end_scale: f64,
}

impl Default for TimeRemapSegment {
    fn default() -> Self {
        Self {
            start_frame: 0.0,
            end_frame: 0.0,
            start_scale: 1.0,
            end_scale: 1.0,
        }
    }
}

impl TimeRemapSegment {
    /// Construct a constant-speed segment over `[start_frame, end_frame)`.
    ///
    /// Non-finite endpoints default to `0.0`, `end_frame` is clamped to
    /// `>= start_frame`, and negative scales are clamped to `0.0`.
    pub fn constant(start_frame: f64, end_frame: f64, scale: f64) -> Self {
        Self::ramp(start_frame, end_frame, scale, scale)
    }

    /// Construct a linearly ramping speed segment from `start_scale` to
    /// `end_scale` over `[start_frame, end_frame)`.
    pub fn ramp(start_frame: f64, end_frame: f64, start_scale: f64, end_scale: f64) -> Self {
        let start = if start_frame.is_finite() {
            start_frame.max(0.0)
        } else {
            0.0
        };
        let end = if end_frame.is_finite() {
            end_frame.max(start)
        } else {
            start
        };
        Self {
            start_frame: start,
            end_frame: end,
            start_scale: sanitize_time_scale(start_scale),
            end_scale: sanitize_time_scale(end_scale),
        }
    }
}

#[inline]
fn sanitize_time_scale(scale: f64) -> f64 {
    if scale.is_finite() {
        scale.max(0.0)
    } else {
        1.0
    }
}

/// Piecewise monotonic time-remapping curve converting raw playback frames into
/// story frames.
///
/// Outside any explicitly configured [`TimeRemapSegment`], playback runs at
/// `1.0x` normal speed. Because speed scales are non-negative and integrated
/// analytically, [`Self::remap_frame`] is continuous and monotonically
/// non-decreasing everywhere.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TimeRemap {
    /// Time-scaling segments, typically ordered by [`TimeRemapSegment::start_frame`].
    pub segments: Vec<TimeRemapSegment>,
}

impl TimeRemap {
    /// Construct an identity remap (constant `1.0x` everywhere).
    #[inline]
    pub fn identity() -> Self {
        Self {
            segments: Vec::new(),
        }
    }

    /// Construct an empty (identity) time remap.
    #[inline]
    pub fn new() -> Self {
        Self::identity()
    }

    /// Insert a segment while keeping [`Self::segments`] sorted by `start_frame`.
    pub fn push(&mut self, segment: TimeRemapSegment) -> &mut Self {
        let idx = self
            .segments
            .partition_point(|s| s.start_frame.total_cmp(&segment.start_frame).is_le());
        self.segments.insert(idx, segment);
        self
    }

    /// Builder helper appending a [`TimeRemapSegment`].
    pub fn with_segment(mut self, segment: TimeRemapSegment) -> Self {
        self.push(segment);
        self
    }

    /// Append a constant-speed segment over `[start_frame, end_frame)`.
    pub fn push_constant(&mut self, start_frame: f64, end_frame: f64, scale: f64) -> &mut Self {
        self.push(TimeRemapSegment::constant(start_frame, end_frame, scale))
    }

    /// Append a linear speed-ramp segment from `start_scale` to `end_scale`.
    pub fn push_ramp(
        &mut self,
        start_frame: f64,
        end_frame: f64,
        start_scale: f64,
        end_scale: f64,
    ) -> &mut Self {
        self.push(TimeRemapSegment::ramp(
            start_frame,
            end_frame,
            start_scale,
            end_scale,
        ))
    }

    /// Slice of configured time-remap segments.
    #[inline]
    pub fn segments(&self) -> &[TimeRemapSegment] {
        &self.segments
    }

    /// Map a raw playback frame to its corresponding monotonic story frame.
    ///
    /// Returns `0.0` for non-finite or `<= 0.0` inputs.
    pub fn remap_frame(&self, raw_frame: f64) -> f64 {
        if !raw_frame.is_finite() || raw_frame <= 0.0 {
            return 0.0;
        }
        if self.segments.is_empty() {
            return raw_frame;
        }

        let is_sorted = self
            .segments
            .windows(2)
            .all(|w| w[0].start_frame <= w[1].start_frame);
        if is_sorted {
            eval_sorted_time_remap(raw_frame, &self.segments)
        } else {
            let mut sorted = self.segments.clone();
            sorted.sort_by(|a, b| a.start_frame.total_cmp(&b.start_frame));
            eval_sorted_time_remap(raw_frame, &sorted)
        }
    }
}

fn eval_sorted_time_remap(raw_frame: f64, segments: &[TimeRemapSegment]) -> f64 {
    let mut cursor = 0.0_f64;
    let mut story = 0.0_f64;

    for seg in segments {
        if raw_frame <= cursor {
            break;
        }
        if !seg.start_frame.is_finite() || !seg.end_frame.is_finite() {
            continue;
        }
        let seg_start = seg.start_frame.max(0.0);
        let seg_end = seg.end_frame.max(seg_start);
        let full_dur = seg_end - seg_start;
        if full_dur <= 0.0 {
            continue;
        }

        // Advance at 1.0x across any gap prior to this segment.
        if seg_start > cursor {
            let gap_end = seg_start.min(raw_frame);
            story += gap_end - cursor;
            cursor = gap_end;
            if raw_frame <= cursor {
                break;
            }
        }

        // Skip if an earlier overlapping segment already covered past seg_end.
        if seg_end <= cursor {
            continue;
        }

        // Exact integral of linear speed ramp across [cursor, seg_stop].
        let seg_stop = seg_end.min(raw_frame);
        let s0 = sanitize_time_scale(seg.start_scale);
        let s1 = sanitize_time_scale(seg.end_scale);
        let u0 = ((cursor - seg_start) / full_dur).clamp(0.0, 1.0);
        let u1 = ((seg_stop - seg_start) / full_dur).clamp(0.0, 1.0);
        let scale_u0 = s0 + (s1 - s0) * u0;
        let scale_u1 = s0 + (s1 - s0) * u1;
        story += (seg_stop - cursor) * 0.5 * (scale_u0 + scale_u1);
        cursor = seg_stop;
    }

    // Advance at 1.0x past the last segment.
    if raw_frame > cursor {
        story += raw_frame - cursor;
    }

    story
}

/// Interpolation easing curve between adjacent keyframes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Curve {
    /// Stepped hold: remains `0.0` for `u < 1.0` and snaps to `1.0` at `u >= 1.0`.
    /// Essential for anime pose-to-pose timing.
    Hold,
    /// Constant-velocity linear interpolation.
    #[default]
    Linear,
    /// Standard CSS/animation cubic Bézier with endpoints `(0, 0)` and `(1, 1)`.
    ///
    /// `x1` and `x2` are clamped to `[0.0, 1.0]` to guarantee a monotonic time
    /// parameter; `y1` and `y2` may lie outside `[0.0, 1.0]` for anticipation
    /// and overshoot.
    CubicBezier {
        /// First control point X coordinate in `[0.0, 1.0]`.
        x1: f32,
        /// First control point Y coordinate (unclamped).
        y1: f32,
        /// Second control point X coordinate in `[0.0, 1.0]`.
        x2: f32,
        /// Second control point Y coordinate (unclamped).
        y2: f32,
    },
    /// Damped harmonic spring settle reaching `0.0` at `u = 0.0` and settling
    /// smoothly to exact `1.0` at `u = 1.0`.
    SpringSettle {
        /// Exponential decay rate (`>= 0.0`; higher values settle faster).
        damping: f32,
        /// Oscillation frequency in cycles over `u` in `[0.0, 1.0]` (`>= 0.0`).
        frequency: f32,
    },
}

impl Curve {
    /// Explosive sakuga pose snap: rapid launch followed by a crisp lock-in.
    pub const ANIME_SNAP: Self = Self::CubicBezier {
        x1: 0.05,
        y1: 0.95,
        x2: 0.15,
        y2: 1.0,
    };

    /// Wind-up anticipation curve dipping below `0.0` before launching to `1.0`.
    pub const ANTICIPATION: Self = Self::CubicBezier {
        x1: 0.36,
        y1: 0.0,
        x2: 0.66,
        y2: -0.56,
    };

    /// Energetic follow-through curve overshooting past `1.0` before settling.
    pub const OVERSHOOT: Self = Self::CubicBezier {
        x1: 0.34,
        y1: 1.56,
        x2: 0.64,
        y2: 1.0,
    };

    /// Fast exponential deceleration (`easeOutExpo`).
    pub const EASE_OUT_EXPO: Self = Self::CubicBezier {
        x1: 0.16,
        y1: 1.0,
        x2: 0.3,
        y2: 1.0,
    };

    /// Slow tension build-up into an explosive finish (`easeInExpo`).
    pub const EASE_IN_EXPO: Self = Self::CubicBezier {
        x1: 0.7,
        y1: 0.0,
        x2: 0.84,
        y2: 0.0,
    };

    /// Symmetric cubic ease-in-out S-curve (`easeInOutCubic`).
    pub const EASE_IN_OUT_CUBIC: Self = Self::CubicBezier {
        x1: 0.65,
        y1: 0.0,
        x2: 0.35,
        y2: 1.0,
    };

    /// Evaluate the curve at normalized progress `u` in `[0.0, 1.0]`.
    ///
    /// Non-finite inputs return `0.0`. Values `<= 0.0` return `0.0` and values
    /// `>= 1.0` return `1.0`.
    pub fn eval(self, u: f32) -> f32 {
        if !u.is_finite() || u <= 0.0 {
            return 0.0;
        }
        if u >= 1.0 {
            return 1.0;
        }
        match self {
            Self::Hold => 0.0,
            Self::Linear => u,
            Self::CubicBezier { x1, y1, x2, y2 } => eval_cubic_bezier(u, x1, y1, x2, y2),
            Self::SpringSettle { damping, frequency } => eval_spring_settle(u, damping, frequency),
        }
    }
}

fn eval_cubic_bezier(u: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    let x = f64::from(u);
    let x1 = f64::from(clamp01(x1));
    let x2 = f64::from(clamp01(x2));
    let y1 = if y1.is_finite() { f64::from(y1) } else { 0.0 };
    let y2 = if y2.is_finite() { f64::from(y2) } else { 1.0 };

    let cx = 3.0 * x1;
    let bx = 3.0 * (x2 - x1) - cx;
    let ax = 1.0 - cx - bx;

    let cy = 3.0 * y1;
    let by = 3.0 * (y2 - y1) - cy;
    let ay = 1.0 - cy - by;

    let sample_x = |t: f64| ((ax * t + bx) * t + cx) * t;
    let sample_dx = |t: f64| (3.0 * ax * t + 2.0 * bx) * t + cx;
    let sample_y = |t: f64| ((ay * t + by) * t + cy) * t;

    let mut lo = 0.0_f64;
    let mut hi = 1.0_f64;
    let mut t = x;
    let mut converged = false;

    // Safeguarded Newton-Raphson iterations with live bracket tightening.
    for _ in 0..8 {
        let err = sample_x(t) - x;
        if err.abs() < 1.0e-7 {
            converged = true;
            break;
        }
        if err < 0.0 {
            lo = t;
        } else {
            hi = t;
        }
        let slope = sample_dx(t);
        if slope.abs() < 1.0e-6 {
            break;
        }
        let next = t - err / slope;
        if next <= lo || next >= hi {
            break;
        }
        t = next;
    }

    // Guaranteed-convergence bisection fallback on the tightened [lo, hi] bracket.
    if !converged {
        for _ in 0..32 {
            t = 0.5 * (lo + hi);
            let err = sample_x(t) - x;
            if err.abs() < 1.0e-7 || (hi - lo) < 1.0e-9 {
                break;
            }
            if err < 0.0 {
                lo = t;
            } else {
                hi = t;
            }
        }
    }

    let y = sample_y(t);
    if y.is_finite() {
        y as f32
    } else {
        u
    }
}

fn eval_spring_settle(u: f32, damping: f32, frequency: f32) -> f32 {
    let u_f64 = f64::from(u);
    let d = if damping.is_finite() {
        f64::from(damping).max(0.0)
    } else {
        6.0
    };
    let f = if frequency.is_finite() {
        f64::from(frequency).max(0.0)
    } else {
        1.5
    };
    let envelope = (1.0 - u_f64) * (-d * u_f64).exp();
    let oscillation = (TAU * f * u_f64).cos();
    let val = 1.0 - envelope * oscillation;
    if val.is_finite() {
        val as f32
    } else {
        1.0
    }
}

/// Trait for values that can be interpolated along a [`KeyTrack`].
pub trait Interpolate: Clone {
    /// Interpolate from `self` toward `other` by factor `t`.
    ///
    /// Note that `t` may fall outside `[0.0, 1.0]` when driven by anticipation
    /// or overshoot curves.
    fn interpolate(&self, other: &Self, t: f32) -> Self;
}

impl Interpolate for f32 {
    #[inline]
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        lerp(*self, *other, t)
    }
}

impl Interpolate for f64 {
    #[inline]
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        self + (other - self) * f64::from(t)
    }
}

impl Interpolate for Vec2 {
    #[inline]
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        self.lerp(*other, t)
    }
}

impl Interpolate for Transform2d {
    #[inline]
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        self.lerp(*other, t)
    }
}

/// A single timed keyframe on a [`KeyTrack`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Keyframe<T> {
    /// Timeline position in frames.
    pub frame: f64,
    /// Value authored at [`Self::frame`].
    pub value: T,
    /// Outgoing easing curve from this keyframe to the next keyframe.
    pub curve: Curve,
}

impl<T> Keyframe<T> {
    /// Construct a new keyframe at `frame` with `value` and outgoing `curve`.
    #[inline]
    pub const fn new(frame: f64, value: T, curve: Curve) -> Self {
        Self {
            frame,
            value,
            curve,
        }
    }
}

/// Sorted animation track of typed [`Keyframe`] values sampled at arbitrary
/// continuous frames.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeyTrack<T> {
    keys: Vec<Keyframe<T>>,
}

impl<T> Default for KeyTrack<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> KeyTrack<T> {
    /// Construct an empty keyframe track.
    #[inline]
    pub fn new() -> Self {
        Self { keys: Vec::new() }
    }

    /// Builder helper inserting a keyframe at `frame` with `value` and `curve`.
    pub fn with_key(mut self, frame: f64, value: T, curve: Curve) -> Self {
        self.push(Keyframe::new(frame, value, curve));
        self
    }

    /// Insert a [`Keyframe`] while maintaining ascending order by `frame`.
    ///
    /// Keyframes with non-finite `frame` coordinates are ignored.
    pub fn push(&mut self, key: Keyframe<T>) {
        if !key.frame.is_finite() {
            return;
        }
        let idx = self.keys.partition_point(|k| k.frame <= key.frame);
        self.keys.insert(idx, key);
    }

    /// Read-only slice of all keyframes in ascending frame order.
    #[inline]
    pub fn keys(&self) -> &[Keyframe<T>] {
        &self.keys
    }

    /// Returns `true` if the track contains no keyframes.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// Number of keyframes in the track.
    #[inline]
    pub fn len(&self) -> usize {
        self.keys.len()
    }
}

impl<T: Interpolate> KeyTrack<T> {
    /// Sample the track at continuous `frame`.
    ///
    /// - Returns `None` if the track is empty or `frame` is non-finite.
    /// - Clamps to the first keyframe value for frames before the first key.
    /// - Clamps to the last keyframe value for frames at or after the last key.
    /// - Evaluates the left keyframe's [`Curve`] between adjacent keyframes.
    pub fn sample(&self, frame: f64) -> Option<T> {
        if self.keys.is_empty() || !frame.is_finite() {
            return None;
        }

        let idx = self.keys.partition_point(|k| k.frame <= frame);
        if idx == 0 {
            return Some(self.keys[0].value.clone());
        }
        if idx >= self.keys.len() {
            return Some(self.keys[self.keys.len() - 1].value.clone());
        }

        let k0 = &self.keys[idx - 1];
        let k1 = &self.keys[idx];
        if frame == k0.frame {
            return Some(k0.value.clone());
        }

        let span = k1.frame - k0.frame;
        if !span.is_finite() || span <= 0.0 {
            return Some(k0.value.clone());
        }

        let u = ((frame - k0.frame) / span) as f32;
        let eased = k0.curve.eval(u);
        Some(k0.value.interpolate(&k1.value, eased))
    }

    /// Sample the track at `frame`, falling back to `default` if the track is
    /// empty or `frame` is non-finite.
    #[inline]
    pub fn sample_or(&self, frame: f64, default: T) -> T {
        self.sample(frame).unwrap_or(default)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx_eq_f64(a: f64, b: f64, eps: f64) -> bool {
        (a - b).abs() <= eps
    }

    fn approx_eq_f32(a: f32, b: f32, eps: f32) -> bool {
        (a - b).abs() <= eps
    }

    #[test]
    fn frame_rate_conversions_and_round_trips() {
        assert_eq!(FrameRate::new(0, 1), None);
        assert_eq!(FrameRate::new(24, 0), None);
        let custom = FrameRate::new(12, 1).expect("valid rational frame rate");
        assert_eq!(custom.numerator(), 12);
        assert_eq!(custom.denominator(), 1);
        assert!(approx_eq_f64(custom.fps(), 12.0, 1.0e-12));

        // 24 fps
        assert!(approx_eq_f64(FrameRate::FPS_24.fps(), 24.0, 1.0e-12));
        assert!(approx_eq_f64(
            FrameRate::FPS_24.frame_duration_secs(),
            1.0 / 24.0,
            1.0e-12
        ));
        assert!(approx_eq_f64(
            FrameRate::FPS_24.frame_to_secs(24),
            1.0,
            1.0e-12
        ));
        assert_eq!(FrameRate::FPS_24.secs_to_frame(1.0), 24);
        assert_eq!(FrameRate::FPS_24.secs_to_frame(0.5), 12);

        // 60 fps round-trip across tricky fractions (e.g. 11/60)
        for frame in 0..240u64 {
            let secs = FrameRate::FPS_60.frame_to_secs(frame);
            assert_eq!(FrameRate::FPS_60.secs_to_frame(secs), frame);
        }

        // 23.976 fps (24000 / 1001) exact rational alignment
        assert!(approx_eq_f64(
            FrameRate::FPS_23_976.fps(),
            24_000.0 / 1_001.0,
            1.0e-12
        ));
        assert!(approx_eq_f64(
            FrameRate::FPS_23_976.frame_to_secs(24_000),
            1_001.0,
            1.0e-12
        ));
        assert_eq!(FrameRate::FPS_23_976.secs_to_frame(1_001.0), 24_000);
        for frame in 0..120u64 {
            let secs = FrameRate::FPS_23_976.frame_to_secs(frame);
            assert_eq!(FrameRate::FPS_23_976.secs_to_frame(secs), frame);
        }

        // Non-finite and negative safety
        assert_eq!(FrameRate::FPS_24.secs_to_frame(f64::NAN), 0);
        assert_eq!(FrameRate::FPS_24.secs_to_frame(f64::INFINITY), 0);
        assert_eq!(FrameRate::FPS_24.secs_to_frame(-2.5), 0);
        assert!(approx_eq_f64(
            FrameRate::FPS_24.secs_to_frame_f64(f64::NAN),
            0.0,
            1.0e-12
        ));
    }

    #[test]
    fn cadence_quantization() {
        assert_eq!(Cadence::OnOnes.step_size(), 1);
        assert_eq!(Cadence::OnTwos.step_size(), 2);
        assert_eq!(Cadence::OnThrees.step_size(), 3);
        assert_eq!(Cadence::OnN(0).step_size(), 1);
        assert_eq!(Cadence::OnN(4).step_size(), 4);

        let ones: Vec<u64> = (0..6).map(|f| Cadence::OnOnes.quantize(f)).collect();
        assert_eq!(ones, vec![0, 1, 2, 3, 4, 5]);

        let twos: Vec<u64> = (0..6).map(|f| Cadence::OnTwos.quantize(f)).collect();
        assert_eq!(twos, vec![0, 0, 2, 2, 4, 4]);

        let threes: Vec<u64> = (0..9).map(|f| Cadence::OnThrees.quantize(f)).collect();
        assert_eq!(threes, vec![0, 0, 0, 3, 3, 3, 6, 6, 6]);

        let clamped_zero: Vec<u64> = (0..4).map(|f| Cadence::OnN(0).quantize(f)).collect();
        assert_eq!(clamped_zero, vec![0, 1, 2, 3]);
    }

    #[test]
    fn xsheet_blanks_uneven_holds_and_loop_modes() {
        let mut sheet = XSheet::new();
        sheet
            .push_cel(10, 2) // frames 0, 1
            .push_blank(1) // frame 2
            .push_cel(20, 3); // frames 3, 4, 5

        assert_eq!(sheet.total_frames(), 6);
        assert!(!sheet.is_empty());

        // Once: clamps to final frame (cel 20)
        let once: Vec<Option<usize>> = (0..9).map(|f| sheet.sample(f, LoopMode::Once)).collect();
        assert_eq!(
            once,
            vec![
                Some(10),
                Some(10),
                None,
                Some(20),
                Some(20),
                Some(20),
                Some(20),
                Some(20),
                Some(20),
            ]
        );

        // Hold: holds final frame indefinitely
        assert_eq!(sheet.sample(100, LoopMode::Hold), Some(20));

        // Loop: wraps cleanly back to frame 0
        let looped: Vec<Option<usize>> = (0..10).map(|f| sheet.sample(f, LoopMode::Loop)).collect();
        assert_eq!(
            looped,
            vec![
                Some(10),
                Some(10),
                None,
                Some(20),
                Some(20),
                Some(20),
                Some(10),
                Some(10),
                None,
                Some(20),
            ]
        );

        // PingPong: 0,1,2,3,4,5,4,3,2,1,0,1
        let ping_pong: Vec<Option<usize>> = (0..12)
            .map(|f| sheet.sample(f, LoopMode::PingPong))
            .collect();
        assert_eq!(
            ping_pong,
            vec![
                Some(10), // 0
                Some(10), // 1
                None,     // 2
                Some(20), // 3
                Some(20), // 4
                Some(20), // 5
                Some(20), // 4
                Some(20), // 3
                None,     // 2
                Some(10), // 1
                Some(10), // 0
                Some(10), // 1
            ]
        );

        // Pattern builder on twos
        let pattern = XSheet::from_pattern(&[0, 1, 2], Cadence::OnTwos);
        assert_eq!(pattern.total_frames(), 6);
        assert_eq!(pattern.sample(0, LoopMode::Loop), Some(0));
        assert_eq!(pattern.sample(1, LoopMode::Loop), Some(0));
        assert_eq!(pattern.sample(2, LoopMode::Loop), Some(1));
        assert_eq!(pattern.sample(4, LoopMode::Loop), Some(2));

        // Empty sheet
        let empty = XSheet::new();
        assert_eq!(empty.sample(0, LoopMode::Loop), None);
    }

    #[test]
    fn hit_stop_pause_and_continuity() {
        let stops = [
            HitStop::new(20, 3).with_micro_jitter(1.5),
            HitStop::new(10, 4).with_micro_jitter(2.5), // intentionally unsorted
        ];

        // Before first hit-stop
        let s0 = apply_hit_stops(9.5, &stops);
        assert!(!s0.frozen);
        assert!(approx_eq_f64(s0.effective_frame, 9.5, 1.0e-12));
        assert!(approx_eq_f32(s0.micro_jitter, 0.0, 1.0e-6));

        // Inside first hit-stop [10, 14)
        let s1 = apply_hit_stops(10.0, &stops);
        assert!(s1.frozen);
        assert!(approx_eq_f64(s1.effective_frame, 10.0, 1.0e-12));
        assert!(approx_eq_f32(s1.stop_progress, 0.0, 1.0e-6));
        assert!(approx_eq_f32(s1.micro_jitter, 2.5, 1.0e-6));

        let s2 = apply_hit_stops(12.0, &stops);
        assert!(s2.frozen);
        assert!(approx_eq_f64(s2.effective_frame, 10.0, 1.0e-12));
        assert!(approx_eq_f32(s2.stop_progress, 0.5, 1.0e-6));

        // Immediately after first hit-stop: no teleporting!
        let s3 = apply_hit_stops(14.0, &stops);
        assert!(!s3.frozen);
        assert!(approx_eq_f64(s3.effective_frame, 10.0, 1.0e-12));

        let s4 = apply_hit_stops(15.5, &stops);
        assert!(!s4.frozen);
        assert!(approx_eq_f64(s4.effective_frame, 11.5, 1.0e-12));

        // Second hit-stop triggers when effective_frame reaches 20 (at raw 24)
        let s5 = apply_hit_stops(25.5, &stops);
        assert!(s5.frozen);
        assert!(approx_eq_f64(s5.effective_frame, 20.0, 1.0e-12));
        assert!(approx_eq_f32(s5.stop_progress, 0.5, 1.0e-6));
        assert!(approx_eq_f32(s5.micro_jitter, 1.5, 1.0e-6));

        // Resumes smoothly at raw 27 -> effective 20.0, raw 28 -> effective 21.0
        let s6 = apply_hit_stops(27.0, &stops);
        assert!(!s6.frozen);
        assert!(approx_eq_f64(s6.effective_frame, 20.0, 1.0e-12));

        let s7 = apply_hit_stops(28.0, &stops);
        assert!(!s7.frozen);
        assert!(approx_eq_f64(s7.effective_frame, 21.0, 1.0e-12));

        // NaN safety
        let nan_sample = apply_hit_stops(f64::NAN, &stops);
        assert!(!nan_sample.frozen);
        assert!(approx_eq_f64(nan_sample.effective_frame, 0.0, 1.0e-12));
    }

    #[test]
    fn time_remap_slow_mo_ramp_and_speed_up_continuity() {
        let id = TimeRemap::identity();
        assert!(approx_eq_f64(id.remap_frame(12.5), 12.5, 1.0e-12));

        // 0..10 at 1.0x -> 10 story frames
        // 10..18 at constant 0.25x -> +2 story frames (reaches 12.0)
        // 18..22 ramping 0.25x -> 1.0x -> avg 0.625 * 4 = +2.5 story frames (reaches 14.5)
        // 22..26 at 2.0x -> +8 story frames (reaches 22.5)
        // 26.. at 1.0x -> resumes smoothly from 22.5
        let mut remap = TimeRemap::new();
        remap
            .push_constant(10.0, 18.0, 0.25)
            .push_ramp(18.0, 22.0, 0.25, 1.0)
            .push_constant(22.0, 26.0, 2.0);

        assert!(approx_eq_f64(remap.remap_frame(0.0), 0.0, 1.0e-12));
        assert!(approx_eq_f64(remap.remap_frame(10.0), 10.0, 1.0e-12));
        assert!(approx_eq_f64(remap.remap_frame(14.0), 11.0, 1.0e-12));
        assert!(approx_eq_f64(remap.remap_frame(18.0), 12.0, 1.0e-12));
        assert!(approx_eq_f64(remap.remap_frame(22.0), 14.5, 1.0e-12));
        assert!(approx_eq_f64(remap.remap_frame(24.0), 18.5, 1.0e-12));
        assert!(approx_eq_f64(remap.remap_frame(26.0), 22.5, 1.0e-12));
        assert!(approx_eq_f64(remap.remap_frame(30.0), 26.5, 1.0e-12));

        // Verify strict monotonicity and continuity across fine samples
        let mut prev = 0.0;
        for step in 0..=320 {
            let raw = f64::from(step) * 0.1;
            let story = remap.remap_frame(raw);
            assert!(story >= prev, "time went backwards at raw={raw}");
            assert!(
                story - prev <= 0.25,
                "unexpected discontinuity at raw={raw}: delta={}",
                story - prev
            );
            prev = story;
        }

        // Non-finite and negative safety
        assert!(approx_eq_f64(remap.remap_frame(f64::NAN), 0.0, 1.0e-12));
        assert!(approx_eq_f64(remap.remap_frame(-5.0), 0.0, 1.0e-12));
    }

    #[test]
    fn curve_endpoints_hold_and_bezier_accuracy() {
        let continuous_curves = [
            Curve::Linear,
            Curve::ANIME_SNAP,
            Curve::ANTICIPATION,
            Curve::OVERSHOOT,
            Curve::EASE_OUT_EXPO,
            Curve::EASE_IN_EXPO,
            Curve::EASE_IN_OUT_CUBIC,
            Curve::SpringSettle {
                damping: 6.0,
                frequency: 1.5,
            },
        ];

        for curve in continuous_curves {
            assert!(approx_eq_f32(curve.eval(0.0), 0.0, 1.0e-6));
            assert!(approx_eq_f32(curve.eval(1.0), 1.0, 1.0e-6));
            assert!(approx_eq_f32(curve.eval(f32::NAN), 0.0, 1.0e-6));
            assert!(approx_eq_f32(curve.eval(-1.0), 0.0, 1.0e-6));
            assert!(approx_eq_f32(curve.eval(2.0), 1.0, 1.0e-6));
        }

        // Hold stays 0.0 until u >= 1.0
        assert!(approx_eq_f32(Curve::Hold.eval(0.0), 0.0, 1.0e-6));
        assert!(approx_eq_f32(Curve::Hold.eval(0.5), 0.0, 1.0e-6));
        assert!(approx_eq_f32(Curve::Hold.eval(0.9999), 0.0, 1.0e-6));
        assert!(approx_eq_f32(Curve::Hold.eval(1.0), 1.0, 1.0e-6));

        // Monotonic presets remain non-decreasing on [0, 1]
        for curve in [
            Curve::ANIME_SNAP,
            Curve::EASE_OUT_EXPO,
            Curve::EASE_IN_EXPO,
            Curve::EASE_IN_OUT_CUBIC,
        ] {
            let mut prev = 0.0_f32;
            for i in 0..=100 {
                let u = i as f32 / 100.0;
                let y = curve.eval(u);
                assert!(y + 1.0e-5 >= prev, "non-monotonic at u={u}: {y} < {prev}");
                prev = y;
            }
        }

        // Symmetry of EASE_IN_OUT_CUBIC at midpoint
        assert!(approx_eq_f32(
            Curve::EASE_IN_OUT_CUBIC.eval(0.5),
            0.5,
            1.0e-5
        ));

        // Anticipation dips below 0.0; overshoot rises above 1.0
        assert!(Curve::ANTICIPATION.eval(0.45) < 0.0);
        assert!(Curve::OVERSHOOT.eval(0.5) > 1.0);

        // Exact check against parametric cubic Bezier sample at known t = 0.5
        // For (x1=0.2, y1=0.8, x2=0.4, y2=1.4):
        // B_x(0.5) = 0.125 * (3*0.2 + 3*0.4 + 1.0) = 0.35
        // B_y(0.5) = 0.125 * (3*0.8 + 3*1.4 + 1.0) = 0.95
        let custom = Curve::CubicBezier {
            x1: 0.2,
            y1: 0.8,
            x2: 0.4,
            y2: 1.4,
        };
        assert!(approx_eq_f32(custom.eval(0.35), 0.95, 1.0e-5));

        // Inflection-point Bezier (zero slope at t=0.5) exercises bisection fallback
        let inflection = Curve::CubicBezier {
            x1: 1.0,
            y1: 0.0,
            x2: 0.0,
            y2: 1.0,
        };
        assert!(approx_eq_f32(inflection.eval(0.5), 0.5, 1.0e-5));
        assert!(inflection.eval(0.49) < 0.5);
        assert!(inflection.eval(0.51) > 0.5);
    }

    #[test]
    fn key_track_sampling_f32_vec2_and_transform() {
        // Out-of-order insertion maintains sorted order
        let mut scalar = KeyTrack::new()
            .with_key(20.0, 100.0_f32, Curve::Linear)
            .with_key(10.0, 50.0_f32, Curve::Linear);
        scalar.push(Keyframe::new(0.0, 0.0_f32, Curve::Hold));
        assert_eq!(scalar.len(), 3);
        assert!(!scalar.is_empty());

        // Before first key -> clamped to first
        assert!(approx_eq_f32(scalar.sample(-5.0).unwrap(), 0.0, 1.0e-6));
        // Exact first key
        assert!(approx_eq_f32(scalar.sample(0.0).unwrap(), 0.0, 1.0e-6));
        // Between key 0 and key 1 with Hold -> stays at 0.0
        assert!(approx_eq_f32(scalar.sample(5.0).unwrap(), 0.0, 1.0e-6));
        assert!(approx_eq_f32(scalar.sample(9.99).unwrap(), 0.0, 1.0e-6));
        // Exact second key -> snaps to 50.0
        assert!(approx_eq_f32(scalar.sample(10.0).unwrap(), 50.0, 1.0e-6));
        // Midpoint between key 1 (50) and key 2 (100) with Linear -> 75.0
        assert!(approx_eq_f32(scalar.sample(15.0).unwrap(), 75.0, 1.0e-6));
        // Exact last key and after last key -> clamped to 100.0
        assert!(approx_eq_f32(scalar.sample(20.0).unwrap(), 100.0, 1.0e-6));
        assert!(approx_eq_f32(scalar.sample(42.0).unwrap(), 100.0, 1.0e-6));

        // Vec2 track sampling
        let vec_track = KeyTrack::new()
            .with_key(0.0, Vec2::new(0.0, 10.0), Curve::Linear)
            .with_key(10.0, Vec2::new(100.0, 30.0), Curve::Linear);
        let mid = vec_track.sample(5.0).expect("sampled vec2");
        assert!(approx_eq_f32(mid.x, 50.0, 1.0e-5));
        assert!(approx_eq_f32(mid.y, 20.0, 1.0e-5));
        assert_eq!(
            vec_track.sample_or(f64::NAN, Vec2::new(-1.0, -1.0)),
            Vec2::new(-1.0, -1.0)
        );

        // Transform2d interpolation check
        let xform_track = KeyTrack::new()
            .with_key(0.0, Transform2d::IDENTITY, Curve::Linear)
            .with_key(
                10.0,
                Transform2d::from_position(Vec2::new(20.0, -10.0))
                    .with_rotation(1.0)
                    .with_uniform_scale(3.0),
                Curve::Linear,
            );
        let xmid = xform_track.sample(5.0).expect("sampled transform");
        assert!(approx_eq_f32(xmid.position.x, 10.0, 1.0e-5));
        assert!(approx_eq_f32(xmid.position.y, -5.0, 1.0e-5));
        assert!(approx_eq_f32(xmid.rotation, 0.5, 1.0e-5));
        assert!(approx_eq_f32(xmid.scale.x, 2.0, 1.0e-5));

        // Empty track returns None / default
        let empty: KeyTrack<f32> = KeyTrack::new();
        assert!(empty.is_empty());
        assert_eq!(empty.sample(0.0), None);
        assert!(approx_eq_f32(empty.sample_or(0.0, 7.0), 7.0, 1.0e-6));
    }
}
