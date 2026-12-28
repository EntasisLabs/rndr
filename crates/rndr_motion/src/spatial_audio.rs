//! 3D spatial audio mixer with HRTF ITD/ILD panning, distance models, Doppler shift, occlusion, and stereo room reverb.

use std::f32::consts::{FRAC_PI_4, PI, TAU};

use glam::Vec3;

use crate::{Cue, OrbitCamera, Sound};

/// Standard human head half-width in meters for Woodworth ITD modeling (~8.75 cm).
const HEAD_EXTENT_METERS: f32 = 0.0875;
/// Default speed of sound in dry air at 20 °C (meters per second).
const DEFAULT_SPEED_OF_SOUND: f32 = 343.0;
/// Default sample rate used when baking a [`Sound`] asset into mono PCM.
const SOUND_BAKE_SAMPLE_RATE: u32 = 48_000;
/// Default initial capacity for per-source ITD ring buffers (power of two).
const INITIAL_ITD_RING_LEN: usize = 128;
/// Effective pan spread (`< 1.0` keeps realistic far-ear bleed so ITD and head shadow stay audible).
const ILD_PAN_SPREAD: f32 = 0.85;
/// Reference sample rate for Schroeder/Freeverb delay line tuning.
const REVERB_REF_RATE: f32 = 44_100.0;
/// Prime-like left-channel comb filter delay lengths tuned at 44.1 kHz.
const COMB_TUNING_L: [usize; 4] = [1117, 1201, 1307, 1423];
/// Staggered prime-like right-channel comb filter delay lengths tuned at 44.1 kHz.
const COMB_TUNING_R: [usize; 4] = [1151, 1237, 1361, 1459];
/// Left-channel all-pass diffuser delay lengths tuned at 44.1 kHz.
const ALLPASS_TUNING_L: [usize; 2] = [227, 557];
/// Staggered right-channel all-pass diffuser delay lengths tuned at 44.1 kHz.
const ALLPASS_TUNING_R: [usize; 2] = [251, 587];
/// Input attenuation feeding the 4 parallel comb filters to prevent saturation.
const REVERB_INPUT_GAIN: f32 = 0.25;

/// Listener position, orientation, and velocity in right-handed 3D world space (Y up).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AudioListener {
    /// World-space listener position in meters.
    pub position: Vec3,
    /// Unit forward direction the listener faces.
    pub forward: Vec3,
    /// Unit upward direction of the listener's head.
    pub up: Vec3,
    /// World-space listener velocity in meters per second (used for Doppler shift).
    pub velocity: Vec3,
}

impl Default for AudioListener {
    fn default() -> Self {
        Self {
            position: Vec3::ZERO,
            forward: Vec3::NEG_Z,
            up: Vec3::Y,
            velocity: Vec3::ZERO,
        }
    }
}

impl AudioListener {
    /// Builds a listener synced to an [`OrbitCamera`] with the given world-space `velocity`.
    pub fn from_camera(camera: &OrbitCamera, velocity: Vec3) -> Self {
        let eye = camera.eye();
        let raw_forward = camera.target - eye;
        let forward = if raw_forward.length_squared() > 1e-12 {
            raw_forward.normalize()
        } else {
            Vec3::NEG_Z
        };
        let raw_right = forward.cross(Vec3::Y);
        let right = if raw_right.length_squared() > 1e-12 {
            raw_right.normalize()
        } else {
            Vec3::X
        };
        let up = right.cross(forward).normalize_or_zero();
        Self {
            position: eye,
            forward,
            up: if up.length_squared() > 1e-12 {
                up
            } else {
                Vec3::Y
            },
            velocity,
        }
    }

    /// Computes the unit right-hand vector perpendicular to [`Self::forward`] and [`Self::up`].
    pub fn right(&self) -> Vec3 {
        let fwd = self.forward.normalize_or_zero();
        let up = self.up.normalize_or_zero();
        let cross = fwd.cross(up);
        if cross.length_squared() > 1e-12 {
            cross.normalize()
        } else {
            let fallback_up = if fwd.y.abs() < 0.9 { Vec3::Y } else { Vec3::Z };
            let alt = fwd.cross(fallback_up);
            if alt.length_squared() > 1e-12 {
                alt.normalize()
            } else {
                Vec3::X
            }
        }
    }
}

/// Distance attenuation curve used by [`DistanceAttenuation`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DistanceModel {
    /// Inverse distance rolloff: `ref / (ref + rolloff * (d - ref))`.
    #[default]
    Inverse,
    /// Linear rolloff from `1.0` at `ref_distance` to `0.0` at `max_distance`.
    Linear,
    /// Exponential distance rolloff: `(d / ref)^(-rolloff)`.
    Exponential,
}

/// Controls how a spatial sound source fades with distance from the listener.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DistanceAttenuation {
    /// Mathematical rolloff curve.
    pub model: DistanceModel,
    /// Reference distance in meters below which gain stays at `1.0`.
    pub ref_distance: f32,
    /// Maximum distance in meters (used as the zero-gain point for [`DistanceModel::Linear`]).
    pub max_distance: f32,
    /// Rolloff rate multiplier (`1.0` is physically nominal, `0.0` disables attenuation).
    pub rolloff: f32,
}

impl Default for DistanceAttenuation {
    fn default() -> Self {
        Self {
            model: DistanceModel::Inverse,
            ref_distance: 1.0,
            max_distance: 50.0,
            rolloff: 1.0,
        }
    }
}

impl DistanceAttenuation {
    /// Evaluates the linear distance attenuation gain in `[0.0, 1.0]` at `distance` meters.
    pub fn gain(&self, distance: f32) -> f32 {
        if !distance.is_finite() {
            return 0.0;
        }
        let ref_d = self.ref_distance.max(1e-4);
        let max_d = self.max_distance.max(ref_d);
        let rolloff = self.rolloff.max(0.0);
        let d = distance.max(0.0);

        let g = match self.model {
            DistanceModel::Inverse => {
                let effective = d.max(ref_d);
                let denom = ref_d + rolloff * (effective - ref_d);
                if denom <= 1e-6 {
                    1.0
                } else {
                    ref_d / denom
                }
            }
            DistanceModel::Linear => {
                let span = max_d - ref_d;
                if span <= 1e-6 {
                    if d <= ref_d {
                        1.0
                    } else {
                        0.0
                    }
                } else {
                    let clamped = d.clamp(ref_d, max_d);
                    1.0 - rolloff * ((clamped - ref_d) / span)
                }
            }
            DistanceModel::Exponential => {
                let effective = d.max(ref_d);
                (effective / ref_d).powf(-rolloff)
            }
        };

        if g.is_finite() {
            g.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

/// Directional sound radiation cone for a [`SpatialSource`].
///
/// Angles are measured as cone half-angles in radians from [`Self::direction`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SoundCone {
    /// World-space direction the sound emitter faces.
    pub direction: Vec3,
    /// Inner full-gain half-angle in radians (`0.0..=PI`).
    pub inner_angle: f32,
    /// Outer half-angle in radians (`inner_angle..=PI`) beyond which gain equals [`Self::outer_gain`].
    pub outer_angle: f32,
    /// Linear gain applied outside [`Self::outer_angle`] (`0.0..=1.0`).
    pub outer_gain: f32,
}

impl SoundCone {
    /// Evaluates directional gain for a vector `to_listener` pointing from the source to the listener.
    pub fn gain(&self, to_listener: Vec3) -> f32 {
        if !to_listener.is_finite() {
            return 0.0;
        }
        if !self.direction.is_finite() {
            return 1.0;
        }
        let to_len_sq = to_listener.length_squared();
        let dir_len_sq = self.direction.length_squared();
        if !to_len_sq.is_finite() {
            return 0.0;
        }
        if to_len_sq <= 1e-12 || !dir_len_sq.is_finite() || dir_len_sq <= 1e-12 {
            return 1.0;
        }
        let dir = self.direction / dir_len_sq.sqrt();
        let toward = to_listener / to_len_sq.sqrt();
        let dot = dir.dot(toward);
        if !dot.is_finite() {
            return 0.0;
        }
        let angle = dot.clamp(-1.0, 1.0).acos();

        let inner = if self.inner_angle.is_finite() {
            self.inner_angle.clamp(0.0, PI)
        } else {
            0.0
        };
        let outer = if self.outer_angle.is_finite() {
            self.outer_angle.clamp(inner, PI)
        } else {
            inner
        };
        let outer_g = if self.outer_gain.is_finite() {
            self.outer_gain.clamp(0.0, 1.0)
        } else {
            0.0
        };

        let result = if angle <= inner {
            1.0
        } else if angle >= outer || (outer - inner) <= 1e-6 {
            outer_g
        } else {
            let t = ((angle - inner) / (outer - inner)).clamp(0.0, 1.0);
            let smooth = t * t * (3.0 - 2.0 * t);
            1.0 + (outer_g - 1.0) * smooth
        };

        if result.is_finite() {
            result.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

/// Generational handle identifying a [`SpatialSource`] inside a [`SpatialMixer`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SourceId {
    index: usize,
    generation: u64,
}

/// Per-block spatial DSP parameters linearly ramped per sample to avoid clicks and zipper noise.
#[derive(Clone, Copy, Debug)]
struct BlockParams {
    total_gain: f32,
    occ_alpha: f32,
    delay_l: f32,
    delay_r: f32,
    shadow_alpha_l: f32,
    shadow_alpha_r: f32,
    gain_l: f32,
    gain_r: f32,
}

/// A mono PCM audio emitter positioned in 3D space with per-source spatial DSP state.
#[derive(Clone, Debug)]
pub struct SpatialSource {
    /// World-space position of the source in meters.
    pub position: Vec3,
    /// World-space velocity of the source in meters per second.
    pub velocity: Vec3,
    /// Linear source gain multiplier (`1.0` is unity).
    pub gain: f32,
    /// Playback pitch multiplier (`1.0` is native speed).
    pub pitch: f32,
    /// Whether playback wraps around to the start upon reaching the end.
    pub looping: bool,
    /// Whether this source is actively playing.
    pub playing: bool,
    /// Distance attenuation configuration.
    pub attenuation: DistanceAttenuation,
    /// Optional directional radiation cone.
    pub cone: Option<SoundCone>,
    /// Acoustic occlusion factor (`0.0` = clear line-of-sight, `1.0` = heavily muffled behind wall).
    pub occlusion: f32,
    /// Doppler pitch-shift scale (`1.0` = physical speed of sound, `0.0` = disabled).
    pub doppler_factor: f32,

    samples: Vec<f32>,
    sample_rate: u32,
    playhead: f64,
    finished: bool,
    occlusion_lp_state: f32,
    shadow_lp_left: f32,
    shadow_lp_right: f32,
    itd_ring: Vec<f32>,
    itd_write_pos: usize,
    itd_tail_samples: usize,
    prev_params: Option<BlockParams>,
}

impl SpatialSource {
    /// Creates a playing spatial source from mono floating-point PCM samples in `[-1.0, 1.0]`.
    pub fn from_mono_pcm(samples: Vec<f32>, sample_rate: u32, position: Vec3) -> Self {
        let finished = samples.is_empty();
        Self {
            position,
            velocity: Vec3::ZERO,
            gain: 1.0,
            pitch: 1.0,
            looping: false,
            playing: true,
            attenuation: DistanceAttenuation::default(),
            cone: None,
            occlusion: 0.0,
            doppler_factor: 1.0,
            samples,
            sample_rate: sample_rate.max(1),
            playhead: 0.0,
            finished,
            occlusion_lp_state: 0.0,
            shadow_lp_left: 0.0,
            shadow_lp_right: 0.0,
            itd_ring: vec![0.0; INITIAL_ITD_RING_LEN],
            itd_write_pos: 0,
            itd_tail_samples: 0,
            prev_params: None,
        }
    }

    /// Synthesizes a pure sine-wave spatial source at `freq_hz` for `duration_secs` seconds.
    pub fn sine_tone(freq_hz: f32, duration_secs: f32, sample_rate: u32, position: Vec3) -> Self {
        let sr = sample_rate.max(1);
        let dur = if duration_secs.is_finite() {
            duration_secs.max(0.0)
        } else {
            0.0
        };
        let count = (f64::from(dur) * f64::from(sr)).round() as usize;
        let phase_inc = TAU * freq_hz / sr as f32;
        let samples = (0..count).map(|i| (i as f32 * phase_inc).sin()).collect();
        Self::from_mono_pcm(samples, sr, position)
    }

    /// Creates a mono spatial source by downmixing a decoded [`Sound`] asset.
    pub fn from_sound(sound: &Sound, position: Vec3) -> Self {
        let duration = sound.seconds().max(0.0);
        let count = (f64::from(duration) * f64::from(SOUND_BAKE_SAMPLE_RATE)).round() as usize;
        let cue = Cue {
            start: 0.0,
            skip: 0.0,
            length: duration,
            volume: 1.0,
        };
        let mut samples = Vec::with_capacity(count);
        for i in 0..count {
            let t = i as f64 / f64::from(SOUND_BAKE_SAMPLE_RATE);
            let [l, r] = sound.at(&cue, t);
            samples.push(0.5 * (l + r));
        }
        Self::from_mono_pcm(samples, SOUND_BAKE_SAMPLE_RATE, position)
    }

    /// Returns `true` if a non-looping source has reached the end of its audio buffer.
    pub fn is_finished(&self) -> bool {
        self.finished || self.samples.is_empty()
    }

    /// Returns the current playback cursor position in seconds.
    pub fn playhead_seconds(&self) -> f32 {
        (self.playhead / f64::from(self.sample_rate)) as f32
    }

    /// Rewinds the source to the beginning and clears its per-source filter and ITD delay states.
    pub fn reset(&mut self) {
        self.playhead = 0.0;
        self.finished = self.samples.is_empty();
        self.occlusion_lp_state = 0.0;
        self.shadow_lp_left = 0.0;
        self.shadow_lp_right = 0.0;
        self.itd_ring.fill(0.0);
        self.itd_write_pos = 0;
        self.itd_tail_samples = 0;
        self.prev_params = None;
    }

    /// Returns `true` while per-source occlusion/head-shadow filters or the ITD delay line still hold audio.
    fn has_active_tail(&self) -> bool {
        self.occlusion_lp_state.abs() > 0.0
            || self.shadow_lp_left.abs() > 0.0
            || self.shadow_lp_right.abs() > 0.0
            || self.itd_tail_samples > 0
    }

    /// Ensures the ITD ring buffer can accommodate `max_delay_samples` without wrap collision.
    fn ensure_itd_capacity(&mut self, max_delay_samples: usize) {
        let needed = (max_delay_samples + 4)
            .max(INITIAL_ITD_RING_LEN)
            .next_power_of_two();
        if self.itd_ring.len() < needed {
            self.itd_ring.resize(needed, 0.0);
            self.itd_ring.fill(0.0);
            self.itd_write_pos = 0;
            self.itd_tail_samples = 0;
        }
    }

    /// Writes `sample` into the ITD ring buffer and returns `(left, right)` delayed samples.
    #[inline]
    fn process_itd(&mut self, sample: f32, delay_l: f32, delay_r: f32) -> (f32, f32) {
        let len = self.itd_ring.len();
        let mask = len - 1;
        let write_idx = self.itd_write_pos;
        let sample = sanitize_sample(sample);
        self.itd_ring[write_idx] = sample;
        if sample.abs() > 0.0 {
            self.itd_tail_samples = len;
        } else {
            self.itd_tail_samples = self.itd_tail_samples.saturating_sub(1);
        }

        let read_delayed = |delay: f32| -> f32 {
            let max_d = (len - 2) as f32;
            let d = sanitize_sample(delay).clamp(0.0, max_d);
            let whole = d.floor() as usize;
            let frac = d - whole as f32;
            let i0 = write_idx.wrapping_sub(whole) & mask;
            let i1 = write_idx.wrapping_sub(whole + 1) & mask;
            let s0 = self.itd_ring[i0];
            let s1 = self.itd_ring[i1];
            s0 + (s1 - s0) * frac
        };

        let out_l = read_delayed(delay_l);
        let out_r = read_delayed(delay_r);
        self.itd_write_pos = (write_idx + 1) & mask;
        (out_l, out_r)
    }

    /// Reads one linearly interpolated sample and advances the playhead by `step`.
    #[inline]
    fn next_sample(&mut self, step: f64) -> f32 {
        let len = self.samples.len();
        if len == 0 || self.finished {
            return 0.0;
        }
        let sample = if self.looping {
            let pos = self.playhead.rem_euclid(len as f64);
            let idx0 = (pos as usize) % len;
            let idx1 = (idx0 + 1) % len;
            let frac = pos.fract() as f32;
            let s0 = sanitize_sample(self.samples[idx0]);
            let s1 = sanitize_sample(self.samples[idx1]);
            s0 + (s1 - s0) * frac
        } else {
            let idx0 = self.playhead as usize;
            if idx0 >= len {
                self.finished = true;
                return 0.0;
            }
            let frac = self.playhead.fract() as f32;
            let s0 = sanitize_sample(self.samples[idx0]);
            let s1 = self
                .samples
                .get(idx0 + 1)
                .copied()
                .map_or(0.0, sanitize_sample);
            s0 + (s1 - s0) * frac
        };

        self.playhead += step;
        if self.looping {
            self.playhead = self.playhead.rem_euclid(len as f64);
        } else if self.playhead >= len as f64 {
            self.finished = true;
        }
        sample
    }
}

/// Configuration for the Schroeder / Freeverb algorithmic stereo room reverb.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReverbConfig {
    /// Virtual room decay length (`0.0..=1.0`, higher values give longer reverb tails).
    pub room_size: f32,
    /// High-frequency absorption inside the feedback combs (`0.0..=1.0`).
    pub damping: f32,
    /// Wet reverberation return level (`0.0..=1.0`).
    pub wet: f32,
    /// Dry direct signal level (`0.0..=1.0`).
    pub dry: f32,
    /// Stereo spread of the wet field (`0.0` = mono, `1.0` = full stereo decorrelation).
    pub width: f32,
}

impl Default for ReverbConfig {
    fn default() -> Self {
        Self::off()
    }
}

impl ReverbConfig {
    /// Dry bypass configuration with reverb disabled.
    pub const fn off() -> Self {
        Self {
            room_size: 0.0,
            damping: 0.5,
            wet: 0.0,
            dry: 1.0,
            width: 1.0,
        }
    }

    /// Intimate, warm room reflections with moderate high-frequency damping.
    pub const fn small_room() -> Self {
        Self {
            room_size: 0.42,
            damping: 0.55,
            wet: 0.22,
            dry: 0.92,
            width: 0.85,
        }
    }

    /// Lush, expansive stone cathedral tail with wide stereo decorrelation.
    pub const fn cathedral() -> Self {
        Self {
            room_size: 0.88,
            damping: 0.28,
            wet: 0.48,
            dry: 0.78,
            width: 1.0,
        }
    }

    /// Deep, bright cavern reverberation with a very long decay tail.
    pub const fn cave() -> Self {
        Self {
            room_size: 0.94,
            damping: 0.15,
            wet: 0.58,
            dry: 0.72,
            width: 1.0,
        }
    }
}

/// Low-pass-damped feedback comb filter (Freeverb / Schroeder building block).
#[derive(Clone, Debug)]
struct CombFilter {
    buffer: Vec<f32>,
    index: usize,
    filter_store: f32,
}

impl CombFilter {
    fn new(delay_len: usize) -> Self {
        Self {
            buffer: vec![0.0; delay_len.max(1)],
            index: 0,
            filter_store: 0.0,
        }
    }

    fn clear(&mut self) {
        self.buffer.fill(0.0);
        self.index = 0;
        self.filter_store = 0.0;
    }

    #[inline]
    fn process(&mut self, input: f32, feedback: f32, damp1: f32) -> f32 {
        let output = self.buffer[self.index];
        let damp2 = 1.0 - damp1;
        let filtered = output * damp2 + self.filter_store * damp1;
        self.filter_store = flush_subnormal(filtered);
        self.buffer[self.index] = flush_subnormal(input + self.filter_store * feedback);
        self.index += 1;
        if self.index >= self.buffer.len() {
            self.index = 0;
        }
        output
    }
}

/// Unity-gain Schroeder all-pass diffuser.
#[derive(Clone, Debug)]
struct AllPassFilter {
    buffer: Vec<f32>,
    index: usize,
}

impl AllPassFilter {
    fn new(delay_len: usize) -> Self {
        Self {
            buffer: vec![0.0; delay_len.max(1)],
            index: 0,
        }
    }

    fn clear(&mut self) {
        self.buffer.fill(0.0);
        self.index = 0;
    }

    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        const COEFF: f32 = 0.5;
        let buf_out = self.buffer[self.index];
        let v = input + buf_out * COEFF;
        let output = buf_out - v * COEFF;
        self.buffer[self.index] = flush_subnormal(v);
        self.index += 1;
        if self.index >= self.buffer.len() {
            self.index = 0;
        }
        output
    }
}

/// Stereo Schroeder / Freeverb room reverb processor (4 parallel combs + 2 series all-passes per channel).
#[derive(Clone, Debug)]
struct StereoReverb {
    config: ReverbConfig,
    combs_l: [CombFilter; 4],
    combs_r: [CombFilter; 4],
    allpasses_l: [AllPassFilter; 2],
    allpasses_r: [AllPassFilter; 2],
}

impl StereoReverb {
    fn new(sample_rate: u32, config: ReverbConfig) -> Self {
        let scale = sample_rate.max(1) as f32 / REVERB_REF_RATE;
        let scaled = |base: usize, extra: usize| -> usize {
            let s = (base as f32 * scale).round() as usize;
            s.max(1) + extra
        };
        let combs_l = COMB_TUNING_L.map(|len| CombFilter::new(scaled(len, 0)));
        let combs_r = COMB_TUNING_R.map(|len| CombFilter::new(scaled(len, 1)));
        let allpasses_l = ALLPASS_TUNING_L.map(|len| AllPassFilter::new(scaled(len, 0)));
        let allpasses_r = ALLPASS_TUNING_R.map(|len| AllPassFilter::new(scaled(len, 1)));
        Self {
            config,
            combs_l,
            combs_r,
            allpasses_l,
            allpasses_r,
        }
    }

    #[inline]
    fn is_bypassed(config: ReverbConfig) -> bool {
        !config.wet.is_finite() || config.wet.clamp(0.0, 2.0) <= 1e-6
    }

    fn clear(&mut self) {
        for comb in &mut self.combs_l {
            comb.clear();
        }
        for comb in &mut self.combs_r {
            comb.clear();
        }
        for ap in &mut self.allpasses_l {
            ap.clear();
        }
        for ap in &mut self.allpasses_r {
            ap.clear();
        }
    }

    fn set_config(&mut self, config: ReverbConfig) {
        let was_bypassed = Self::is_bypassed(self.config);
        let now_bypassed = Self::is_bypassed(config);
        self.config = config;
        if now_bypassed || was_bypassed {
            self.clear();
        }
    }

    #[inline]
    fn process(&mut self, in_l: f32, in_r: f32) -> (f32, f32) {
        let dry = if self.config.dry.is_finite() {
            self.config.dry.clamp(0.0, 2.0)
        } else {
            0.0
        };
        if Self::is_bypassed(self.config) {
            return (in_l * dry, in_r * dry);
        }
        let wet = self.config.wet.clamp(0.0, 2.0);
        let room_size = if self.config.room_size.is_finite() {
            self.config.room_size.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let damping = if self.config.damping.is_finite() {
            self.config.damping.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let width = if self.config.width.is_finite() {
            self.config.width.clamp(0.0, 1.0)
        } else {
            1.0
        };

        let feedback = 0.70 + 0.28 * room_size;
        let damp1 = damping * 0.55;
        let mono_in = (in_l + in_r) * 0.5 * REVERB_INPUT_GAIN;

        let mut wet_l = 0.0;
        let mut wet_r = 0.0;
        for comb in &mut self.combs_l {
            wet_l += comb.process(mono_in, feedback, damp1);
        }
        for comb in &mut self.combs_r {
            wet_r += comb.process(mono_in, feedback, damp1);
        }
        for ap in &mut self.allpasses_l {
            wet_l = ap.process(wet_l);
        }
        for ap in &mut self.allpasses_r {
            wet_r = ap.process(wet_r);
        }

        let wet1 = wet * (width * 0.5 + 0.5);
        let wet2 = wet * ((1.0 - width) * 0.5);
        let out_l = in_l * dry + wet_l * wet1 + wet_r * wet2;
        let out_r = in_r * dry + wet_r * wet1 + wet_l * wet2;
        (out_l, out_r)
    }
}

/// Generational storage slot for a [`SpatialSource`] inside [`SpatialMixer`].
#[derive(Clone, Debug)]
struct SourceSlot {
    generation: u64,
    source: Option<SpatialSource>,
}

/// Real-time 3D stereo spatial audio mixer with HRTF ITD/ILD panning, Doppler shift, occlusion, and reverb.
#[derive(Clone, Debug)]
pub struct SpatialMixer {
    /// Virtual listener pose and velocity.
    pub listener: AudioListener,
    /// Master output gain applied prior to the soft `tanh` limiter (`1.0` is unity).
    pub master_gain: f32,
    /// Speed of sound in meters per second (defaults to `343.0`).
    pub speed_of_sound: f32,

    sample_rate: u32,
    sources: Vec<SourceSlot>,
    free_slots: Vec<usize>,
    reverb: StereoReverb,
}

impl SpatialMixer {
    /// Creates a new stereo spatial audio mixer running at `sample_rate` Hz.
    pub fn new(sample_rate: u32) -> Self {
        let sr = sample_rate.max(1);
        Self {
            listener: AudioListener::default(),
            master_gain: 1.0,
            speed_of_sound: DEFAULT_SPEED_OF_SOUND,
            sample_rate: sr,
            sources: Vec::new(),
            free_slots: Vec::new(),
            reverb: StereoReverb::new(sr, ReverbConfig::off()),
        }
    }

    /// Configures the global stereo room reverb send.
    pub fn set_reverb(&mut self, config: ReverbConfig) {
        self.reverb.set_config(config);
    }

    /// Registers a [`SpatialSource`] and returns its [`SourceId`].
    pub fn add_source(&mut self, source: SpatialSource) -> SourceId {
        if let Some(index) = self.free_slots.pop() {
            let slot = &mut self.sources[index];
            slot.source = Some(source);
            SourceId {
                index,
                generation: slot.generation,
            }
        } else {
            let index = self.sources.len();
            self.sources.push(SourceSlot {
                generation: 0,
                source: Some(source),
            });
            SourceId {
                index,
                generation: 0,
            }
        }
    }

    /// Removes the [`SpatialSource`] identified by `id`, freeing its PCM buffer and allowing slot reuse.
    ///
    /// Returns `true` if the source existed and was removed, or `false` if `id` was already removed or invalid.
    pub fn remove_source(&mut self, id: SourceId) -> bool {
        let Some(slot) = self.sources.get_mut(id.index) else {
            return false;
        };
        if slot.generation != id.generation || slot.source.is_none() {
            return false;
        }
        slot.source = None;
        slot.generation = slot.generation.wrapping_add(1);
        self.free_slots.push(id.index);
        true
    }

    /// Returns a shared reference to the source identified by `id`, if it exists.
    pub fn source(&self, id: SourceId) -> Option<&SpatialSource> {
        let slot = self.sources.get(id.index)?;
        if slot.generation == id.generation {
            slot.source.as_ref()
        } else {
            None
        }
    }

    /// Returns a mutable reference to the source identified by `id`, if it exists.
    pub fn source_mut(&mut self, id: SourceId) -> Option<&mut SpatialSource> {
        let slot = self.sources.get_mut(id.index)?;
        if slot.generation == id.generation {
            slot.source.as_mut()
        } else {
            None
        }
    }

    /// Returns the mixer output sample rate in Hz.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Returns the number of sources that are currently playing and not finished.
    pub fn active_sources(&self) -> usize {
        self.sources
            .iter()
            .filter_map(|slot| slot.source.as_ref())
            .filter(|s| s.playing && !s.is_finished())
            .count()
    }

    /// Computes the physical Doppler pitch-shift ratio clamped safely to `[0.25, 4.0]`.
    ///
    /// Approaching sources yield values `> 1.0`; receding sources yield values `< 1.0`.
    pub fn compute_doppler_ratio(&self, src_pos: Vec3, src_vel: Vec3, doppler_factor: f32) -> f32 {
        compute_doppler_ratio_raw(
            self.listener.position,
            self.listener.velocity,
            self.speed_of_sound,
            src_pos,
            src_vel,
            doppler_factor,
        )
    }

    /// Renders interleaved stereo samples (`[L0, R0, L1, R1, ...]`) into `out_stereo`.
    ///
    /// Clears `out_stereo`, mixes all playing sources with fractional Doppler resampling,
    /// distance/cone attenuation, occlusion filtering, Woodworth ITD delay, equal-power ILD
    /// panning, far-ear head-shadow filtering, stereo room reverb, and a final soft `tanh`
    /// limiter bounded strictly within `[-1.0, 1.0]`.
    pub fn mix_frame(&mut self, out_stereo: &mut [f32]) {
        out_stereo.fill(0.0);
        let frames = out_stereo.len() / 2;
        if frames == 0 {
            return;
        }

        let listener_pos = self.listener.position;
        let listener_vel = self.listener.velocity;
        let listener_right = self.listener.right();
        let speed_of_sound = if self.speed_of_sound.is_finite() {
            self.speed_of_sound.max(1.0)
        } else {
            DEFAULT_SPEED_OF_SOUND
        };
        let mixer_rate = self.sample_rate as f32;
        let mixer_rate_f64 = f64::from(self.sample_rate);
        let frames_f32 = frames as f32;

        for slot in &mut self.sources {
            let Some(source) = slot.source.as_mut() else {
                continue;
            };
            if !source.playing || (source.is_finished() && !source.has_active_tail()) {
                continue;
            }

            let to_src = source.position - listener_pos;
            let distance = to_src.length();
            let dist_gain = source.attenuation.gain(distance);
            let cone_gain = match source.cone {
                Some(cone) => {
                    let g = cone.gain(-to_src);
                    if g.is_finite() {
                        g.clamp(0.0, 1.0)
                    } else {
                        0.0
                    }
                }
                None => 1.0,
            };
            let src_gain = if source.gain.is_finite() {
                source.gain.max(0.0)
            } else {
                0.0
            };
            let total_gain = sanitize_sample(src_gain * dist_gain * cone_gain);

            let doppler = compute_doppler_ratio_raw(
                listener_pos,
                listener_vel,
                speed_of_sound,
                source.position,
                source.velocity,
                source.doppler_factor,
            );
            let pitch = if source.pitch.is_finite() {
                source.pitch.clamp(0.01, 16.0)
            } else {
                1.0
            };
            let step = f64::from(pitch)
                * f64::from(doppler)
                * (f64::from(source.sample_rate) / mixer_rate_f64);

            let occ_alpha = occlusion_lpf_alpha(source.occlusion, mixer_rate);

            let az_sin = if distance.is_finite() && distance > 1e-6 {
                let dot = (to_src / distance).dot(listener_right);
                if dot.is_finite() {
                    dot.clamp(-1.0, 1.0)
                } else {
                    0.0
                }
            } else {
                0.0
            };
            let theta = az_sin.asin().abs();
            // Woodworth spherical-head ITD formula: (a / c) * (|theta| + sin(|theta|)).
            let itd_secs = (HEAD_EXTENT_METERS / speed_of_sound) * (theta + theta.sin());
            let itd_samples = sanitize_sample(itd_secs * mixer_rate).max(0.0);
            let (delay_l, delay_r) = if az_sin >= 0.0 {
                (itd_samples, 0.0)
            } else {
                (0.0, itd_samples)
            };

            // Equal-power ILD panning (gain_l^2 + gain_r^2 == 1.0).
            let pan_angle = (az_sin * ILD_PAN_SPREAD + 1.0) * FRAC_PI_4;
            let gain_l = pan_angle.cos();
            let gain_r = pan_angle.sin();

            // Gentle far-ear head-shadow low-pass filter.
            let shadow_alpha_l = head_shadow_lpf_alpha(az_sin.max(0.0), mixer_rate);
            let shadow_alpha_r = head_shadow_lpf_alpha((-az_sin).max(0.0), mixer_rate);

            let target = BlockParams {
                total_gain,
                occ_alpha,
                delay_l,
                delay_r,
                shadow_alpha_l,
                shadow_alpha_r,
                gain_l,
                gain_r,
            };
            let prev = source.prev_params.unwrap_or(target);

            let max_delay = prev
                .delay_l
                .max(prev.delay_r)
                .max(target.delay_l)
                .max(target.delay_r);
            source.ensure_itd_capacity(max_delay.ceil() as usize);

            for frame in 0..frames {
                let t = (frame + 1) as f32 / frames_f32;
                let frame_total_gain = lerp(prev.total_gain, target.total_gain, t);
                let frame_occ_alpha = lerp(prev.occ_alpha, target.occ_alpha, t);
                let frame_delay_l = lerp(prev.delay_l, target.delay_l, t);
                let frame_delay_r = lerp(prev.delay_r, target.delay_r, t);
                let frame_shadow_alpha_l = lerp(prev.shadow_alpha_l, target.shadow_alpha_l, t);
                let frame_shadow_alpha_r = lerp(prev.shadow_alpha_r, target.shadow_alpha_r, t);
                let frame_gain_l = lerp(prev.gain_l, target.gain_l, t);
                let frame_gain_r = lerp(prev.gain_r, target.gain_r, t);

                let raw = source.next_sample(step);
                let scaled = raw * frame_total_gain;
                source.occlusion_lp_state += frame_occ_alpha * (scaled - source.occlusion_lp_state);
                source.occlusion_lp_state = flush_subnormal(source.occlusion_lp_state);
                let occluded = source.occlusion_lp_state;

                let (delayed_l, delayed_r) =
                    source.process_itd(occluded, frame_delay_l, frame_delay_r);

                source.shadow_lp_left += frame_shadow_alpha_l * (delayed_l - source.shadow_lp_left);
                source.shadow_lp_right +=
                    frame_shadow_alpha_r * (delayed_r - source.shadow_lp_right);
                source.shadow_lp_left = flush_subnormal(source.shadow_lp_left);
                source.shadow_lp_right = flush_subnormal(source.shadow_lp_right);

                out_stereo[frame * 2] += source.shadow_lp_left * frame_gain_l;
                out_stereo[frame * 2 + 1] += source.shadow_lp_right * frame_gain_r;
            }

            source.prev_params = Some(target);
        }

        let master = if self.master_gain.is_finite() {
            self.master_gain.max(0.0)
        } else {
            0.0
        };
        for frame in 0..frames {
            let dry_l = out_stereo[frame * 2];
            let dry_r = out_stereo[frame * 2 + 1];
            let (wet_l, wet_r) = self.reverb.process(dry_l, dry_r);
            out_stereo[frame * 2] = soft_limit(wet_l * master);
            out_stereo[frame * 2 + 1] = soft_limit(wet_r * master);
        }
    }
}

/// Computes the clamped Doppler frequency ratio without borrowing the full mixer.
fn compute_doppler_ratio_raw(
    listener_pos: Vec3,
    listener_vel: Vec3,
    speed_of_sound: f32,
    src_pos: Vec3,
    src_vel: Vec3,
    doppler_factor: f32,
) -> f32 {
    let factor = if doppler_factor.is_finite() {
        doppler_factor.max(0.0)
    } else {
        0.0
    };
    if factor <= 1e-6 {
        return 1.0;
    }
    let c = if speed_of_sound.is_finite() {
        speed_of_sound.max(1.0)
    } else {
        DEFAULT_SPEED_OF_SOUND
    };
    let to_src = src_pos - listener_pos;
    let dist = to_src.length();
    if dist <= 1e-6 || !dist.is_finite() {
        return 1.0;
    }
    let dir = to_src / dist;
    let v_listener = listener_vel.dot(dir);
    let v_source = src_vel.dot(dir);
    let num = (c + factor * v_listener).max(c * 0.05);
    let den = (c + factor * v_source).max(c * 0.05);
    let ratio = num / den;
    if ratio.is_finite() {
        ratio.clamp(0.25, 4.0)
    } else {
        1.0
    }
}

/// One-pole low-pass filter alpha for acoustic occlusion (`0.0` = pass-through, `1.0` = 200 Hz).
fn occlusion_lpf_alpha(occlusion: f32, sample_rate: f32) -> f32 {
    let occ = if occlusion.is_finite() {
        occlusion.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if occ <= 1e-4 {
        return 1.0;
    }
    let cutoff_hz = 20_000.0 * (200.0_f32 / 20_000.0).powf(occ);
    (1.0 - (-TAU * cutoff_hz / sample_rate).exp()).clamp(0.0, 1.0)
}

/// One-pole low-pass filter alpha for far-ear head-shadowing (`0.0` = near ear, `1.0` = 1.5 kHz).
fn head_shadow_lpf_alpha(shadow: f32, sample_rate: f32) -> f32 {
    let s = if shadow.is_finite() {
        shadow.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if s <= 1e-4 {
        return 1.0;
    }
    let cutoff_hz = 18_000.0 * (1_500.0_f32 / 18_000.0).powf(s);
    (1.0 - (-TAU * cutoff_hz / sample_rate).exp()).clamp(0.0, 1.0)
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn sanitize_sample(x: f32) -> f32 {
    if x.is_finite() {
        x
    } else {
        0.0
    }
}

#[inline]
fn flush_subnormal(x: f32) -> f32 {
    if x.abs() < 1e-20 || !x.is_finite() {
        0.0
    } else {
        x
    }
}

#[inline]
fn soft_limit(x: f32) -> f32 {
    if x.is_finite() {
        x.tanh().clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_RATE: u32 = 48_000;

    fn channel_rms(stereo: &[f32]) -> (f32, f32) {
        let frames = stereo.len() / 2;
        assert!(frames > 0);
        let mut sum_l = 0.0_f64;
        let mut sum_r = 0.0_f64;
        for f in 0..frames {
            let l = f64::from(stereo[f * 2]);
            let r = f64::from(stereo[f * 2 + 1]);
            sum_l += l * l;
            sum_r += r * r;
        }
        (
            (sum_l / frames as f64).sqrt() as f32,
            (sum_r / frames as f64).sqrt() as f32,
        )
    }

    fn upward_zero_crossings(stereo: &[f32], channel: usize) -> usize {
        let frames = stereo.len() / 2;
        let mut count = 0;
        for f in 1..frames {
            let prev = stereo[(f - 1) * 2 + channel];
            let curr = stereo[f * 2 + channel];
            if prev <= 0.0 && curr > 0.0 {
                count += 1;
            }
        }
        count
    }

    #[test]
    fn panning_ild_and_itd_for_right_left_and_center() {
        // Right source (+X): R RMS significantly higher than L RMS.
        let mut mixer_r = SpatialMixer::new(TEST_RATE);
        mixer_r.add_source(SpatialSource::sine_tone(
            600.0,
            0.1,
            TEST_RATE,
            Vec3::new(3.0, 0.0, 0.0),
        ));
        let mut buf_r = vec![0.0; 4800 * 2];
        mixer_r.mix_frame(&mut buf_r);
        let (rms_l_r, rms_r_r) = channel_rms(&buf_r);
        assert!(
            rms_r_r > rms_l_r * 4.0,
            "right source should be much louder in R ({rms_r_r}) than L ({rms_l_r})"
        );

        // Left source (-X): symmetric — L RMS significantly higher than R RMS.
        let mut mixer_l = SpatialMixer::new(TEST_RATE);
        mixer_l.add_source(SpatialSource::sine_tone(
            600.0,
            0.1,
            TEST_RATE,
            Vec3::new(-3.0, 0.0, 0.0),
        ));
        let mut buf_l = vec![0.0; 4800 * 2];
        mixer_l.mix_frame(&mut buf_l);
        let (rms_l_l, rms_r_l) = channel_rms(&buf_l);
        assert!(
            rms_l_l > rms_r_l * 4.0,
            "left source should be much louder in L ({rms_l_l}) than R ({rms_r_l})"
        );
        assert!((rms_l_l - rms_r_r).abs() < 1e-4);
        assert!((rms_r_l - rms_l_r).abs() < 1e-4);

        // Centered source (-Z): equal L and R.
        let mut mixer_c = SpatialMixer::new(TEST_RATE);
        mixer_c.add_source(SpatialSource::sine_tone(
            600.0,
            0.1,
            TEST_RATE,
            Vec3::new(0.0, 0.0, -3.0),
        ));
        let mut buf_c = vec![0.0; 4800 * 2];
        mixer_c.mix_frame(&mut buf_c);
        let (rms_l_c, rms_r_c) = channel_rms(&buf_c);
        assert!(rms_l_c > 0.1);
        assert!(
            (rms_l_c - rms_r_c).abs() < 1e-6,
            "centered source must match L ({rms_l_c}) and R ({rms_r_c})"
        );

        // Woodworth ITD arrival check: impulse on right arrives ~0.65ms earlier in R than L.
        let mut mixer_itd = SpatialMixer::new(TEST_RATE);
        mixer_itd.add_source(SpatialSource::from_mono_pcm(
            vec![1.0],
            TEST_RATE,
            Vec3::new(2.0, 0.0, 0.0),
        ));
        let mut buf_itd = vec![0.0; 128 * 2];
        mixer_itd.mix_frame(&mut buf_itd);
        let peak_l = (0..128)
            .max_by(|&a, &b| buf_itd[a * 2].abs().total_cmp(&buf_itd[b * 2].abs()))
            .unwrap();
        let peak_r = (0..128)
            .max_by(|&a, &b| {
                buf_itd[a * 2 + 1]
                    .abs()
                    .total_cmp(&buf_itd[b * 2 + 1].abs())
            })
            .unwrap();
        assert!(
            peak_l > peak_r + 20 && peak_l < peak_r + 45,
            "expected ~31-sample (~0.65ms) ITD delay on far ear: peak_l={peak_l}, peak_r={peak_r}"
        );
    }

    #[test]
    fn distance_attenuation_monotonically_decreases_across_models() {
        let distances = [0.5_f32, 1.0, 2.0, 5.0, 10.0, 20.0, 35.0, 50.0];
        for model in [
            DistanceModel::Inverse,
            DistanceModel::Linear,
            DistanceModel::Exponential,
        ] {
            let att = DistanceAttenuation {
                model,
                ref_distance: 1.0,
                max_distance: 50.0,
                rolloff: 1.0,
            };
            assert!((att.gain(0.5) - 1.0).abs() < 1e-6);
            assert!((att.gain(1.0) - 1.0).abs() < 1e-6);
            let mut prev = att.gain(distances[1]);
            for &d in &distances[2..] {
                let g = att.gain(d);
                assert!(
                    g < prev,
                    "{model:?}: gain should strictly decrease past ref_distance (d={d}: {g} vs {prev})"
                );
                prev = g;
            }
            if model == DistanceModel::Linear {
                assert!(
                    att.gain(50.0).abs() < 1e-6,
                    "Linear attenuation must reach 0.0 at max_distance"
                );
                assert!(att.gain(75.0).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn directional_sound_cone_attenuates_off_axis_and_behind() {
        let cone = SoundCone {
            direction: Vec3::Z,
            inner_angle: 0.4,
            outer_angle: 1.2,
            outer_gain: 0.15,
        };
        assert!((cone.gain(Vec3::Z) - 1.0).abs() < 1e-6);
        assert!((cone.gain(Vec3::new(0.2, 0.0, 1.0)) - 1.0).abs() < 1e-6);
        let mid = cone.gain(Vec3::new(0.8_f32.sin(), 0.0, 0.8_f32.cos()));
        assert!(
            mid > 0.15 && mid < 1.0,
            "expected transition gain, got {mid}"
        );
        assert!((cone.gain(Vec3::NEG_Z) - 0.15).abs() < 1e-6);

        // Verify inside SpatialMixer: source facing listener is much louder than facing away.
        let mut facing = SpatialMixer::new(TEST_RATE);
        let mut src_front =
            SpatialSource::sine_tone(440.0, 0.05, TEST_RATE, Vec3::new(0.0, 0.0, -4.0));
        src_front.cone = Some(cone);
        facing.add_source(src_front);
        let mut buf_front = vec![0.0; 2400 * 2];
        facing.mix_frame(&mut buf_front);

        let mut away = SpatialMixer::new(TEST_RATE);
        let mut src_back =
            SpatialSource::sine_tone(440.0, 0.05, TEST_RATE, Vec3::new(0.0, 0.0, -4.0));
        src_back.cone = Some(SoundCone {
            direction: Vec3::NEG_Z,
            ..cone
        });
        away.add_source(src_back);
        let mut buf_back = vec![0.0; 2400 * 2];
        away.mix_frame(&mut buf_back);

        let (rms_front, _) = channel_rms(&buf_front);
        let (rms_back, _) = channel_rms(&buf_back);
        assert!(
            rms_front > rms_back * 4.0,
            "front cone ({rms_front}) should be much louder than back ({rms_back})"
        );
    }

    #[test]
    fn doppler_shift_raises_pitch_approaching_and_lowers_receding() {
        let pos = Vec3::new(0.0, 0.0, -20.0);
        let vel_approach = Vec3::new(0.0, 0.0, 60.0);
        let vel_recede = Vec3::new(0.0, 0.0, -60.0);

        let mixer = SpatialMixer::new(TEST_RATE);
        let ratio_approach = mixer.compute_doppler_ratio(pos, vel_approach, 1.0);
        let ratio_recede = mixer.compute_doppler_ratio(pos, vel_recede, 1.0);
        let ratio_disabled = mixer.compute_doppler_ratio(pos, vel_approach, 0.0);
        assert!(ratio_approach > 1.15, "got {ratio_approach}");
        assert!(ratio_recede < 0.88, "got {ratio_recede}");
        assert!((ratio_disabled - 1.0).abs() < 1e-6);

        // Render audio and compare zero-crossing frequency.
        let mut mix_app = SpatialMixer::new(TEST_RATE);
        let mut src_app = SpatialSource::sine_tone(440.0, 0.4, TEST_RATE, pos);
        src_app.velocity = vel_approach;
        src_app.looping = true;
        mix_app.add_source(src_app);
        let mut buf_app = vec![0.0; 12_000 * 2];
        mix_app.mix_frame(&mut buf_app);

        let mut mix_rec = SpatialMixer::new(TEST_RATE);
        let mut src_rec = SpatialSource::sine_tone(440.0, 0.4, TEST_RATE, pos);
        src_rec.velocity = vel_recede;
        src_rec.looping = true;
        mix_rec.add_source(src_rec);
        let mut buf_rec = vec![0.0; 12_000 * 2];
        mix_rec.mix_frame(&mut buf_rec);

        let zc_app = upward_zero_crossings(&buf_app, 0);
        let zc_rec = upward_zero_crossings(&buf_rec, 0);
        assert!(
            zc_app > zc_rec + 25,
            "approaching zero-crossings ({zc_app}) must exceed receding ({zc_rec})"
        );
    }

    #[test]
    fn occlusion_filter_muffles_high_frequency_much_more_than_low_frequency() {
        let measure = |freq_hz: f32, occlusion: f32| -> f32 {
            let mut mixer = SpatialMixer::new(TEST_RATE);
            let mut src =
                SpatialSource::sine_tone(freq_hz, 0.15, TEST_RATE, Vec3::new(0.0, 0.0, -2.0));
            src.occlusion = occlusion;
            mixer.add_source(src);
            let mut buf = vec![0.0; 7200 * 2];
            mixer.mix_frame(&mut buf);
            // Measure steady-state second half to avoid initial filter transient.
            channel_rms(&buf[3600 * 2..]).0
        };

        let low_clear = measure(150.0, 0.0);
        let low_occ = measure(150.0, 0.9);
        let high_clear = measure(4000.0, 0.0);
        let high_occ = measure(4000.0, 0.9);

        let low_ratio = low_occ / low_clear;
        let high_ratio = high_occ / high_clear;
        assert!(
            low_ratio > 0.7,
            "150 Hz tone should pass mostly intact at occlusion=0.9 (ratio={low_ratio})"
        );
        assert!(
            high_ratio < 0.15,
            "4 kHz tone should be strongly attenuated at occlusion=0.9 (ratio={high_ratio})"
        );
        assert!(low_ratio > high_ratio * 5.0);
    }

    #[test]
    fn cathedral_reverb_produces_decorrelated_stereo_tail_after_impulse() {
        let mut mixer = SpatialMixer::new(TEST_RATE);
        mixer.set_reverb(ReverbConfig::cathedral());
        let id = mixer.add_source(SpatialSource::from_mono_pcm(
            vec![1.0],
            TEST_RATE,
            Vec3::new(0.0, 0.0, -1.0),
        ));

        // First short block contains the dry impulse and finishes the source.
        let mut head = vec![0.0; 256 * 2];
        mixer.mix_frame(&mut head);
        assert!(mixer.source(id).unwrap().is_finished());
        assert_eq!(mixer.active_sources(), 0);

        // Subsequent block (well after the dry impulse finished) carries the stereo reverb tail.
        let mut tail = vec![0.0; 16_000 * 2];
        mixer.mix_frame(&mut tail);
        let (rms_l, rms_r) = channel_rms(&tail);
        assert!(rms_l > 1e-3, "expected audible L reverb tail, got {rms_l}");
        assert!(rms_r > 1e-3, "expected audible R reverb tail, got {rms_r}");

        let diff_rms = {
            let frames = tail.len() / 2;
            let sum: f64 = (0..frames)
                .map(|f| {
                    let d = f64::from(tail[f * 2] - tail[f * 2 + 1]);
                    d * d
                })
                .sum();
            (sum / frames as f64).sqrt() as f32
        };
        assert!(
            diff_rms > 1e-3,
            "expected stereo L != R decorrelation in cathedral tail, got diff_rms={diff_rms}"
        );
    }

    #[test]
    fn loud_multi_source_mix_stays_finite_and_within_unit_bounds() {
        let mut mixer = SpatialMixer::new(TEST_RATE);
        mixer.master_gain = 3.0;
        mixer.set_reverb(ReverbConfig::cave());
        for i in 0..16 {
            let mut src = SpatialSource::sine_tone(
                220.0 + i as f32 * 55.0,
                0.1,
                TEST_RATE,
                Vec3::new((i as f32 - 8.0) * 0.2, 0.0, -1.0),
            );
            src.gain = 5.0;
            mixer.add_source(src);
        }
        let mut out = vec![0.0; 4800 * 2];
        mixer.mix_frame(&mut out);
        assert!(out
            .iter()
            .all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));
        let peak = out.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
        assert!(
            peak > 0.9 && peak <= 1.0,
            "expected loud limited peak, got {peak}"
        );
    }

    #[test]
    fn listener_from_camera_and_source_lifecycle_and_from_sound() {
        let cam = OrbitCamera::looking(Vec3::new(0.0, 2.0, 5.0), Vec3::new(0.0, 2.0, 0.0));
        let listener = AudioListener::from_camera(&cam, Vec3::new(1.0, 0.0, 0.0));
        assert!((listener.position - Vec3::new(0.0, 2.0, 5.0)).length() < 1e-4);
        assert!((listener.forward - Vec3::NEG_Z).length() < 1e-4);
        assert!((listener.up - Vec3::Y).length() < 1e-4);
        assert!((listener.right() - Vec3::X).length() < 1e-4);
        assert_eq!(listener.velocity, Vec3::new(1.0, 0.0, 0.0));

        // Playhead & reset lifecycle.
        let mut mixer = SpatialMixer::new(TEST_RATE);
        let id = mixer.add_source(SpatialSource::sine_tone(
            440.0,
            0.05,
            TEST_RATE,
            Vec3::new(0.0, 0.0, -1.0),
        ));
        assert_eq!(mixer.sample_rate(), TEST_RATE);
        assert_eq!(mixer.active_sources(), 1);
        let mut buf = vec![0.0; 1200 * 2];
        mixer.mix_frame(&mut buf);
        let playhead = mixer.source(id).unwrap().playhead_seconds();
        assert!((playhead - 0.025).abs() < 1e-3);
        mixer.source_mut(id).unwrap().reset();
        assert_eq!(mixer.source(id).unwrap().playhead_seconds(), 0.0);

        // Build a minimal 16-bit mono WAV in memory and load via Sound + SpatialSource::from_sound.
        let sample_count = 800_u32;
        let data_bytes = sample_count * 2;
        let mut wav = Vec::with_capacity(44 + data_bytes as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16_u32.to_le_bytes());
        wav.extend_from_slice(&1_u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&1_u16.to_le_bytes()); // mono
        wav.extend_from_slice(&8000_u32.to_le_bytes()); // rate
        wav.extend_from_slice(&16000_u32.to_le_bytes()); // byte rate
        wav.extend_from_slice(&2_u16.to_le_bytes()); // block align
        wav.extend_from_slice(&16_u16.to_le_bytes()); // bits per sample
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());
        for i in 0..sample_count {
            let v = ((i as f32 * TAU * 400.0 / 8000.0).sin() * 16_000.0) as i16;
            wav.extend_from_slice(&v.to_le_bytes());
        }
        let sound = Sound::read(wav).unwrap();
        let src = SpatialSource::from_sound(&sound, Vec3::new(0.0, 0.0, -2.0));
        assert!(!src.is_finished());
        let mut mixer2 = SpatialMixer::new(TEST_RATE);
        mixer2.add_source(src);
        let mut out = vec![0.0; 2400 * 2];
        mixer2.mix_frame(&mut out);
        let (rms_l, rms_r) = channel_rms(&out);
        assert!(rms_l > 0.05 && (rms_l - rms_r).abs() < 1e-6);
    }

    #[test]
    fn reverb_re_enable_after_bypass_stays_silent() {
        let mut mixer = SpatialMixer::new(TEST_RATE);
        mixer.set_reverb(ReverbConfig::cave());
        let id = mixer.add_source(SpatialSource::sine_tone(
            440.0,
            0.25,
            TEST_RATE,
            Vec3::new(0.0, 0.0, -1.0),
        ));

        // Charge the cave reverb delay lines with an audible tone.
        let mut active = vec![0.0; 12_000 * 2];
        mixer.mix_frame(&mut active);
        let active_peak = active.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
        assert!(
            active_peak > 0.1,
            "expected audible tone, got {active_peak}"
        );

        // Bypass reverb, stop the source, and mix silence.
        mixer.set_reverb(ReverbConfig::off());
        mixer.source_mut(id).unwrap().playing = false;
        let mut silent = vec![0.0; 4800 * 2];
        mixer.mix_frame(&mut silent);

        // Re-enable cave reverb with no playing source: output must stay silent.
        mixer.set_reverb(ReverbConfig::cave());
        let mut reenabled = vec![0.0; 12_000 * 2];
        mixer.mix_frame(&mut reenabled);
        let peak = reenabled.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
        assert!(
            peak < 1e-5,
            "re-enabling reverb after bypass must not replay stale tail, got peak={peak}"
        );
    }

    #[test]
    fn nan_position_with_sound_cone_recovers_on_valid_position() {
        let cone = SoundCone {
            direction: Vec3::Z,
            inner_angle: 0.4,
            outer_angle: 1.2,
            outer_gain: 0.2,
        };
        assert!(cone.gain(Vec3::NAN).abs() < 1e-6);

        let mut mixer = SpatialMixer::new(TEST_RATE);
        let mut src = SpatialSource::sine_tone(440.0, 0.1, TEST_RATE, Vec3::new(0.0, 0.0, -2.0));
        src.looping = true;
        src.occlusion = 0.5;
        src.cone = Some(cone);
        let id = mixer.add_source(src);

        let mut buf = vec![0.0; 1024 * 2];
        mixer.mix_frame(&mut buf);

        // One block with NaN position must produce finite output and not poison filter state.
        mixer.source_mut(id).unwrap().position = Vec3::NAN;
        mixer.mix_frame(&mut buf);
        assert!(
            buf.iter().all(|s| s.is_finite()),
            "output during NaN position block must remain finite"
        );

        // Restoring a valid position must recover non-zero finite audio.
        mixer.source_mut(id).unwrap().position = Vec3::new(0.0, 0.0, -2.0);
        mixer.mix_frame(&mut buf);
        assert!(
            buf.iter().all(|s| s.is_finite()),
            "output after restoring valid position must remain finite"
        );
        let (rms_l, rms_r) = channel_rms(&buf);
        assert!(
            rms_l > 0.05 && rms_r > 0.05,
            "source must recover non-zero audio after NaN block, got L={rms_l}, R={rms_r}"
        );
    }

    #[test]
    fn moving_source_ramps_smoothly_across_block_boundary() {
        let mut mixer = SpatialMixer::new(TEST_RATE);
        let id = mixer.add_source(SpatialSource::from_mono_pcm(
            vec![0.5; 2048],
            TEST_RATE,
            Vec3::new(0.0, 0.0, -1.0),
        ));

        let mut block1 = vec![0.0; 512 * 2];
        mixer.mix_frame(&mut block1);

        mixer.source_mut(id).unwrap().position = Vec3::new(0.0, 0.0, -1.2);
        let mut block2 = vec![0.0; 512 * 2];
        mixer.mix_frame(&mut block2);

        let last_l = block1[511 * 2];
        let first_l = block2[0];
        let boundary_step = (first_l - last_l).abs();
        assert!(
            boundary_step < 0.005,
            "block boundary step should be a smooth ramp (< 0.005), got {boundary_step} (last={last_l}, first={first_l})"
        );

        let end_l = block2[511 * 2];
        assert!(
            end_l < last_l - 0.04,
            "ramp should reach the attenuated 1.2 m level by block end (start={last_l}, end={end_l})"
        );
    }

    #[test]
    fn one_shot_source_preserves_itd_and_filter_tail_across_block_boundaries() {
        let make_mixer = || {
            let mut mixer = SpatialMixer::new(TEST_RATE);
            let mut src =
                SpatialSource::from_mono_pcm(vec![0.8; 480], TEST_RATE, Vec3::new(1.0, 0.0, 0.0));
            src.occlusion = 0.9;
            mixer.add_source(src);
            mixer
        };

        let mut single_mixer = make_mixer();
        let mut single_out = vec![0.0; 4800 * 2];
        single_mixer.mix_frame(&mut single_out);

        let mut chunked_mixer = make_mixer();
        let mut chunked_out = vec![0.0; 4800 * 2];
        for chunk in chunked_out.as_chunks_mut::<{ 480 * 2 }>().0 {
            chunked_mixer.mix_frame(chunk);
        }

        let post_boundary_l = chunked_out[480 * 2..560 * 2]
            .iter()
            .step_by(2)
            .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
        let post_boundary_r = chunked_out[480 * 2 + 1..560 * 2]
            .iter()
            .step_by(2)
            .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
        assert!(
            post_boundary_l > 0.05 && post_boundary_r > 0.1,
            "expected audible occlusion and ITD tail after frame 480, got L={post_boundary_l}, R={post_boundary_r}"
        );

        let max_diff = single_out
            .iter()
            .zip(chunked_out.iter())
            .fold(0.0_f32, |acc, (&a, &b)| acc.max((a - b).abs()));
        assert!(
            max_diff < 1e-5,
            "stitched 480-frame blocks must match single 4800-frame render, max_diff={max_diff}"
        );
    }

    #[test]
    fn remove_source_frees_slots_and_invalidates_stale_ids() {
        let mut mixer = SpatialMixer::new(TEST_RATE);
        let id_a = mixer.add_source(SpatialSource::sine_tone(
            440.0,
            0.1,
            TEST_RATE,
            Vec3::new(-1.0, 0.0, 0.0),
        ));
        let id_b = mixer.add_source(SpatialSource::sine_tone(
            880.0,
            0.1,
            TEST_RATE,
            Vec3::new(1.0, 0.0, 0.0),
        ));
        assert_eq!(mixer.active_sources(), 2);

        assert!(mixer.remove_source(id_a));
        assert!(mixer.source(id_a).is_none());
        assert!(mixer.source_mut(id_a).is_none());
        assert!(!mixer.remove_source(id_a));
        assert!(mixer.source(id_b).is_some());
        assert_eq!(mixer.active_sources(), 1);

        for _ in 0..500 {
            let tmp = mixer.add_source(SpatialSource::from_mono_pcm(
                vec![0.25; 64],
                TEST_RATE,
                Vec3::new(0.0, 0.0, -1.0),
            ));
            assert_ne!(tmp, id_a);
            assert!(mixer.source(id_a).is_none());
            assert!(!mixer.remove_source(id_a));
            assert!(mixer.source(tmp).is_some());
            assert!(mixer.remove_source(tmp));
            assert!(mixer.source(tmp).is_none());
        }

        assert!(mixer.source(id_b).is_some());
        assert_eq!(mixer.active_sources(), 1);
        assert!(
            mixer.sources.len() <= 2,
            "expected slot reuse without unbounded Vec growth, got len={}",
            mixer.sources.len()
        );
    }
}
