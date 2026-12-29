//! Headless parameter models and keyframe tracks for GPU anime post-FX and procedural VFX.
//!
//! These structs stay 100% GPU-free and serializable so cutscenes can author,
//! scrub, inspect, and unit-test post-processing and procedural VFX tracks
//! without enabling the `gpu` feature. When the `gpu` feature is enabled,
//! [`crate::gpu`] uploads these exact parameters into WGSL `GpuEffect` shaders.

use crate::math::{clamp01, lerp};
use crate::timing::Curve;
use serde::{Deserialize, Serialize};

/// Parameters for the full-frame anime post-processing shader (`anime_post.wgsl`).
///
/// Samples the rendered cutscene backdrop and composes radial zoom blur,
/// shockwave UV distortion, radial chromatic aberration, halation bloom,
/// manga screen-tone halftone dots, high-contrast ink impact punch, vignette,
/// and subtle 35mm cel-photography grain.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnimePostParams {
    /// Strength of radial zoom blur emanating from [`Self::focal_point_norm`] (`0.0..=1.0`).
    pub radial_blur_strength: f32,
    /// Number of radial blur taps per pixel (clamped to `4..=24` on GPU).
    pub radial_blur_samples: u32,
    /// Normalized focal point `(u, v)` in `0.0..=1.0` for radial blur, chromatic split, and shockwave.
    pub focal_point_norm: [f32; 2],
    /// Radial RGB chromatic aberration split intensity (`0.0..=1.0`).
    pub chromatic_strength: f32,
    /// Expanding shockwave ring radius in normalized screen-height units (`0.0..=1.5`).
    pub shockwave_radius: f32,
    /// Thickness of the shockwave distortion band (`0.01..=0.4`).
    pub shockwave_width: f32,
    /// UV refraction + edge highlight strength along the shockwave ring (`0.0..=1.0`).
    pub shockwave_strength: f32,
    /// Luminance threshold above which bright slashes/eyes/auras bloom (`0.0..=1.0`).
    pub bloom_threshold: f32,
    /// Intensity of the anime halation bloom halo (`0.0..=2.0`).
    pub bloom_intensity: f32,
    /// Blend strength of manga halftone screen-tone dots in shadows/midtones (`0.0..=1.0`).
    pub halftone_strength: f32,
    /// Dot grid pitch in logical pixels (minimum `2.0`).
    pub halftone_scale: f32,
    /// High-contrast manga ink threshold + polarity punch for impact frames (`0.0..=1.0`).
    pub impact_invert: f32,
    /// Cinematic edge vignette darkening (`0.0..=1.0`).
    pub vignette: f32,
    /// Subtle deterministic 35mm anime cel grain (`0.0..=1.0`).
    pub grain: f32,
    /// Deterministic phase/seed value updated from cutscene frame time.
    pub grain_phase: f32,
}

impl Default for AnimePostParams {
    fn default() -> Self {
        Self::CLEAN
    }
}

impl AnimePostParams {
    /// Neutral pass-through configuration (all effects inactive).
    pub const CLEAN: Self = Self {
        radial_blur_strength: 0.0,
        radial_blur_samples: 12,
        focal_point_norm: [0.5, 0.5],
        chromatic_strength: 0.0,
        shockwave_radius: 0.0, // design-lint: Normalized UV-space shader shockwave radius.
        shockwave_width: 0.08,
        shockwave_strength: 0.0,
        bloom_threshold: 0.72,
        bloom_intensity: 0.0,
        halftone_strength: 0.0,
        halftone_scale: 6.0,
        impact_invert: 0.0,
        vignette: 0.0,
        grain: 0.0,
        grain_phase: 0.0,
    };

    /// Subtle theatrical anime look: soft halation bloom, gentle vignette, and faint cel grain.
    pub const CINEMA_BLOOM: Self = Self {
        bloom_threshold: 0.65,
        bloom_intensity: 0.55,
        vignette: 0.28,
        grain: 0.06,
        ..Self::CLEAN
    };

    /// High-energy sakuga action preset: radial zoom blur, chromatic edge split, and glowing bloom.
    pub const SAKUGA_ACTION: Self = Self {
        radial_blur_strength: 0.42,
        radial_blur_samples: 14,
        chromatic_strength: 0.45,
        bloom_threshold: 0.58,
        bloom_intensity: 0.85,
        vignette: 0.35,
        grain: 0.08,
        ..Self::CLEAN
    };

    /// Explosive impact shockwave preset: refracting ring, chromatic split, and strong radial blur.
    pub const IMPACT_SHOCKWAVE: Self = Self {
        radial_blur_strength: 0.62,
        radial_blur_samples: 16,
        chromatic_strength: 0.75,
        shockwave_radius: 0.42, // design-lint: Normalized UV-space shader shockwave radius.
        shockwave_width: 0.11,
        shockwave_strength: 0.85,
        bloom_threshold: 0.50,
        bloom_intensity: 1.10,
        vignette: 0.40,
        grain: 0.10,
        ..Self::CLEAN
    };

    /// Stylized manga print preset: crisp shadow halftone dots and subtle vignette.
    pub const MANGA_SCREENTONE: Self = Self {
        halftone_strength: 0.68,
        halftone_scale: 5.5,
        bloom_threshold: 0.75,
        bloom_intensity: 0.25,
        vignette: 0.32,
        grain: 0.08,
        ..Self::CLEAN
    };

    /// Builder setting [`Self::focal_point_norm`].
    #[inline]
    pub const fn with_focal_point(mut self, focal: [f32; 2]) -> Self {
        self.focal_point_norm = focal;
        self
    }

    /// Builder setting [`Self::radial_blur_strength`].
    #[inline]
    pub const fn with_radial_blur(mut self, strength: f32) -> Self {
        self.radial_blur_strength = strength;
        self
    }

    /// Builder setting [`Self::chromatic_strength`].
    #[inline]
    pub const fn with_chromatic(mut self, strength: f32) -> Self {
        self.chromatic_strength = strength;
        self
    }

    /// Builder setting shockwave ring parameters.
    #[inline]
    pub const fn with_shockwave(mut self, radius: f32, width: f32, strength: f32) -> Self {
        self.shockwave_radius = radius;
        self.shockwave_width = width;
        self.shockwave_strength = strength;
        self
    }

    /// Builder setting bloom threshold and intensity.
    #[inline]
    pub const fn with_bloom(mut self, threshold: f32, intensity: f32) -> Self {
        self.bloom_threshold = threshold;
        self.bloom_intensity = intensity;
        self
    }

    /// Builder setting manga halftone strength and pixel scale.
    #[inline]
    pub const fn with_halftone(mut self, strength: f32, scale: f32) -> Self {
        self.halftone_strength = strength;
        self.halftone_scale = scale;
        self
    }

    /// Builder setting [`Self::impact_invert`].
    #[inline]
    pub const fn with_impact_invert(mut self, strength: f32) -> Self {
        self.impact_invert = strength;
        self
    }

    /// Builder setting [`Self::vignette`].
    #[inline]
    pub const fn with_vignette(mut self, vignette: f32) -> Self {
        self.vignette = vignette;
        self
    }

    /// Builder setting [`Self::grain`].
    #[inline]
    pub const fn with_grain(mut self, grain: f32) -> Self {
        self.grain = grain;
        self
    }

    /// Whether any post-processing term is non-zero and needs a GPU pass.
    pub fn is_active(&self) -> bool {
        self.radial_blur_strength > 1.0e-4
            || self.chromatic_strength > 1.0e-4
            || self.shockwave_strength > 1.0e-4
            || self.bloom_intensity > 1.0e-4
            || self.halftone_strength > 1.0e-4
            || self.impact_invert > 1.0e-4
            || self.vignette > 1.0e-4
            || self.grain > 1.0e-4
    }

    /// Sanitize all numeric fields into valid finite GPU ranges.
    pub fn sanitized(self) -> Self {
        Self {
            radial_blur_strength: clamp01(self.radial_blur_strength),
            radial_blur_samples: self.radial_blur_samples.clamp(4, 24),
            focal_point_norm: [
                clamp_finite(self.focal_point_norm[0], -0.5, 1.5, 0.5),
                clamp_finite(self.focal_point_norm[1], -0.5, 1.5, 0.5),
            ],
            chromatic_strength: clamp01(self.chromatic_strength),
            shockwave_radius: clamp_finite(self.shockwave_radius, 0.0, 2.0, 0.0),
            shockwave_width: clamp_finite(self.shockwave_width, 0.01, 0.5, 0.08),
            shockwave_strength: clamp01(self.shockwave_strength),
            bloom_threshold: clamp01(self.bloom_threshold),
            bloom_intensity: clamp_finite(self.bloom_intensity, 0.0, 2.5, 0.0),
            halftone_strength: clamp01(self.halftone_strength),
            halftone_scale: clamp_finite(self.halftone_scale, 2.0, 48.0, 6.0),
            impact_invert: clamp01(self.impact_invert),
            vignette: clamp01(self.vignette),
            grain: clamp01(self.grain),
            grain_phase: if self.grain_phase.is_finite() {
                self.grain_phase
            } else {
                0.0
            },
        }
    }

    /// Calm strobe/distortion parameters for `reduced_motion` accessibility while
    /// preserving gentle bloom, halftone, and vignette aesthetics.
    pub fn for_reduced_motion(self) -> Self {
        let s = self.sanitized();
        Self {
            radial_blur_strength: s.radial_blur_strength * 0.15,
            chromatic_strength: s.chromatic_strength * 0.15,
            shockwave_strength: 0.0,
            impact_invert: 0.0,
            grain: s.grain * 0.25,
            ..s
        }
    }

    /// Linearly interpolate between two [`AnimePostParams`] values.
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let u = if t.is_finite() { t } else { 0.0 };
        let samples = lerp(
            self.radial_blur_samples as f32,
            other.radial_blur_samples as f32,
            u,
        )
        .round()
        .clamp(4.0, 24.0) as u32;
        Self {
            radial_blur_strength: lerp(self.radial_blur_strength, other.radial_blur_strength, u),
            radial_blur_samples: samples,
            focal_point_norm: [
                lerp(self.focal_point_norm[0], other.focal_point_norm[0], u),
                lerp(self.focal_point_norm[1], other.focal_point_norm[1], u),
            ],
            chromatic_strength: lerp(self.chromatic_strength, other.chromatic_strength, u),
            shockwave_radius: lerp(self.shockwave_radius, other.shockwave_radius, u),
            shockwave_width: lerp(self.shockwave_width, other.shockwave_width, u),
            shockwave_strength: lerp(self.shockwave_strength, other.shockwave_strength, u),
            bloom_threshold: lerp(self.bloom_threshold, other.bloom_threshold, u),
            bloom_intensity: lerp(self.bloom_intensity, other.bloom_intensity, u),
            halftone_strength: lerp(self.halftone_strength, other.halftone_strength, u),
            halftone_scale: lerp(self.halftone_scale, other.halftone_scale, u),
            impact_invert: lerp(self.impact_invert, other.impact_invert, u),
            vignette: lerp(self.vignette, other.vignette, u),
            grain: lerp(self.grain, other.grain, u),
            grain_phase: lerp(self.grain_phase, other.grain_phase, u),
        }
        .sanitized()
    }
}

/// One timed keyframe in an [`AnimePostTrack`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnimePostKey {
    /// Shot-local frame time.
    pub frame: f64,
    /// Post-FX parameters at [`Self::frame`].
    pub params: AnimePostParams,
    /// Interpolation curve to the following keyframe.
    pub curve: Curve,
}

impl AnimePostKey {
    /// Construct a post-FX keyframe.
    pub const fn new(frame: f64, params: AnimePostParams, curve: Curve) -> Self {
        Self {
            frame,
            params,
            curve,
        }
    }
}

/// Keyframed timeline of [`AnimePostParams`] over a shot.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AnimePostTrack {
    keys: Vec<AnimePostKey>,
}

impl AnimePostTrack {
    /// Empty track (evaluates to [`AnimePostParams::CLEAN`]).
    pub fn new() -> Self {
        Self { keys: Vec::new() }
    }

    /// Track holding a single constant [`AnimePostParams`].
    pub fn constant(params: AnimePostParams) -> Self {
        Self::new().with_key(0.0, params, Curve::Hold)
    }

    /// Builder adding a keyframe in sorted frame order.
    pub fn with_key(mut self, frame: f64, params: AnimePostParams, curve: Curve) -> Self {
        self.push(AnimePostKey::new(frame, params, curve));
        self
    }

    /// Insert a keyframe keeping [`Self::keys`] sorted by frame.
    pub fn push(&mut self, key: AnimePostKey) {
        if !key.frame.is_finite() {
            return;
        }
        let pos = self
            .keys
            .partition_point(|existing| existing.frame <= key.frame);
        self.keys.insert(pos, key);
    }

    /// All keyframes in chronological order.
    #[inline]
    pub fn keys(&self) -> &[AnimePostKey] {
        &self.keys
    }

    /// Whether the track has no keyframes.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// Number of keyframes stored.
    #[inline]
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// Sample interpolated [`AnimePostParams`] at `frame`.
    pub fn sample(&self, frame: f64) -> AnimePostParams {
        if self.keys.is_empty() || !frame.is_finite() {
            return AnimePostParams::CLEAN;
        }
        if frame <= self.keys[0].frame || self.keys.len() == 1 {
            return self.keys[0].params.sanitized();
        }
        let last = self.keys.len() - 1;
        if frame >= self.keys[last].frame {
            return self.keys[last].params.sanitized();
        }
        let next_idx = self.keys.partition_point(|k| k.frame <= frame);
        let prev = self.keys[next_idx - 1];
        let next = self.keys[next_idx];
        let span = next.frame - prev.frame;
        if span <= 1.0e-9 {
            return next.params.sanitized();
        }
        let u = ((frame - prev.frame) / span).clamp(0.0, 1.0) as f32;
        let eased = prev.curve.eval(u);
        prev.params.lerp(next.params, eased)
    }
}

/// Parameters for the procedural anime GPU VFX overlay shader (`anime_vfx.wgsl`).
///
/// Renders layered premultiplied-alpha GPU effects directly on top of the
/// cutscene stage without requiring a backdrop copy: procedural radial
/// speedlines, rising turbulent ki/spirit aura flames, anamorphic energy
/// beams/slash flares, and glowing expanding shockwave rings.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnimeVfxParams {
    /// Procedural GPU radial speedlines intensity (`0.0..=1.0`).
    pub speedlines_intensity: f32,
    /// Angular frequency / ray density for radial speedlines (`8.0..=160.0`).
    pub speedlines_density: f32,
    /// Inner clear keep-out radius around [`Self::center_norm`] (`0.05..=0.9`).
    pub speedlines_inner_radius: f32,
    /// RGBA color of the radial speedlines.
    pub speedlines_rgba: [f32; 4],
    /// Rising turbulent ki / spirit aura intensity (`0.0..=1.5`).
    pub aura_intensity: f32,
    /// Normalized radius of the energy aura envelope (`0.05..=0.8`).
    pub aura_radius: f32,
    /// Hot inner core RGBA color for the ki aura.
    pub aura_primary_rgba: [f32; 4],
    /// Outer plasma rim RGBA color for the ki aura.
    pub aura_secondary_rgba: [f32; 4],
    /// Anamorphic energy beam / slash flare intensity (`0.0..=1.5`).
    pub beam_intensity: f32,
    /// Beam direction angle in radians (y-down screen space).
    pub beam_angle_rad: f32,
    /// Normalized beam half-width (`0.005..=0.25`).
    pub beam_width: f32,
    /// RGBA color of the energy beam.
    pub beam_rgba: [f32; 4],
    /// Glowing expanding shockwave ring intensity (`0.0..=1.5`).
    pub ring_intensity: f32,
    /// Shockwave ring radius in normalized screen-height units (`0.0..=1.5`).
    pub ring_radius: f32,
    /// Shockwave ring band thickness (`0.01..=0.35`).
    pub ring_width: f32,
    /// Normalized focal origin `(u, v)` in `0.0..=1.0` shared by all procedural VFX layers.
    pub center_norm: [f32; 2],
    /// Deterministic animation phase (seconds or frame-stepped phase).
    pub phase: f32,
}

impl Default for AnimeVfxParams {
    fn default() -> Self {
        Self::NONE
    }
}

impl AnimeVfxParams {
    /// All procedural VFX inactive.
    pub const NONE: Self = Self {
        speedlines_intensity: 0.0,
        speedlines_density: 56.0,
        speedlines_inner_radius: 0.28, // design-lint: Normalized UV-space shader VFX radius.
        speedlines_rgba: [0.95, 0.98, 1.0, 0.9],
        aura_intensity: 0.0,
        aura_radius: 0.28, // design-lint: Normalized UV-space shader VFX radius.
        aura_primary_rgba: [0.75, 0.97, 1.0, 1.0],
        aura_secondary_rgba: [0.10, 0.68, 1.0, 0.95],
        beam_intensity: 0.0,
        beam_angle_rad: -0.35,
        beam_width: 0.035,
        beam_rgba: [0.55, 0.95, 1.0, 1.0],
        ring_intensity: 0.0,
        ring_radius: 0.25, // design-lint: Normalized UV-space shader VFX radius.
        ring_width: 0.06,
        center_norm: [0.5, 0.5],
        phase: 0.0,
    };

    /// Electric cyan anime power-up aura with subtle outer focus lines.
    pub const KI_CHARGE: Self = Self {
        speedlines_intensity: 0.45,
        speedlines_density: 64.0,
        speedlines_inner_radius: 0.34, // design-lint: Normalized UV-space shader VFX radius.
        speedlines_rgba: [0.75, 0.95, 1.0, 0.75],
        aura_intensity: 1.05,
        aura_radius: 0.30, // design-lint: Normalized UV-space shader VFX radius.
        aura_primary_rgba: [0.85, 0.99, 1.0, 1.0],
        aura_secondary_rgba: [0.12, 0.72, 1.0, 0.95],
        ..Self::NONE
    };

    /// High-intensity diagonal slash/energy beam with speedlines.
    pub const ENERGY_BEAM: Self = Self {
        speedlines_intensity: 0.65,
        speedlines_density: 72.0,
        speedlines_inner_radius: 0.22, // design-lint: Normalized UV-space shader VFX radius.
        speedlines_rgba: [1.0, 0.92, 0.96, 0.85],
        beam_intensity: 1.25,
        beam_angle_rad: -0.32,
        beam_width: 0.045,
        beam_rgba: [0.45, 0.96, 1.0, 1.0],
        ..Self::NONE
    };

    /// Expanding plasma shockwave ring with crisp focal speedlines.
    pub const SHOCKWAVE_BURST: Self = Self {
        speedlines_intensity: 0.72,
        speedlines_density: 80.0,
        speedlines_inner_radius: 0.20, // design-lint: Normalized UV-space shader VFX radius.
        speedlines_rgba: [1.0, 1.0, 1.0, 0.90],
        ring_intensity: 1.20,
        ring_radius: 0.38, // design-lint: Normalized UV-space shader VFX radius.
        ring_width: 0.08,
        aura_primary_rgba: [1.0, 0.96, 0.92, 1.0],
        aura_secondary_rgba: [1.0, 0.24, 0.56, 0.95],
        ..Self::NONE
    };

    /// Builder setting [`Self::center_norm`].
    #[inline]
    pub const fn with_center(mut self, center: [f32; 2]) -> Self {
        self.center_norm = center;
        self
    }

    /// Builder setting [`Self::phase`].
    #[inline]
    pub const fn with_phase(mut self, phase: f32) -> Self {
        self.phase = phase;
        self
    }

    /// Builder setting procedural speedlines parameters.
    #[inline]
    pub const fn with_speedlines(
        mut self,
        intensity: f32,
        density: f32,
        inner_radius: f32,
        rgba: [f32; 4],
    ) -> Self {
        self.speedlines_intensity = intensity;
        self.speedlines_density = density;
        self.speedlines_inner_radius = inner_radius;
        self.speedlines_rgba = rgba;
        self
    }

    /// Builder setting rising ki/energy aura parameters.
    #[inline]
    pub const fn with_aura(
        mut self,
        intensity: f32,
        radius: f32,
        primary_rgba: [f32; 4],
        secondary_rgba: [f32; 4],
    ) -> Self {
        self.aura_intensity = intensity;
        self.aura_radius = radius;
        self.aura_primary_rgba = primary_rgba;
        self.aura_secondary_rgba = secondary_rgba;
        self
    }

    /// Builder setting anamorphic beam/flare parameters.
    #[inline]
    pub const fn with_beam(
        mut self,
        intensity: f32,
        angle_rad: f32,
        width: f32,
        rgba: [f32; 4],
    ) -> Self {
        self.beam_intensity = intensity;
        self.beam_angle_rad = angle_rad;
        self.beam_width = width;
        self.beam_rgba = rgba;
        self
    }

    /// Builder setting expanding shockwave ring parameters.
    #[inline]
    pub const fn with_ring(mut self, intensity: f32, radius: f32, width: f32) -> Self {
        self.ring_intensity = intensity;
        self.ring_radius = radius;
        self.ring_width = width;
        self
    }

    /// Whether any procedural VFX layer is visible.
    pub fn is_active(&self) -> bool {
        self.speedlines_intensity > 1.0e-4
            || self.aura_intensity > 1.0e-4
            || self.beam_intensity > 1.0e-4
            || self.ring_intensity > 1.0e-4
    }

    /// Sanitize all numeric fields into valid finite GPU ranges.
    pub fn sanitized(self) -> Self {
        Self {
            speedlines_intensity: clamp01(self.speedlines_intensity),
            speedlines_density: clamp_finite(self.speedlines_density, 8.0, 200.0, 56.0),
            speedlines_inner_radius: clamp_finite(self.speedlines_inner_radius, 0.02, 1.2, 0.28),
            speedlines_rgba: sanitize_rgba(self.speedlines_rgba),
            aura_intensity: clamp_finite(self.aura_intensity, 0.0, 2.0, 0.0),
            aura_radius: clamp_finite(self.aura_radius, 0.04, 1.2, 0.28),
            aura_primary_rgba: sanitize_rgba(self.aura_primary_rgba),
            aura_secondary_rgba: sanitize_rgba(self.aura_secondary_rgba),
            beam_intensity: clamp_finite(self.beam_intensity, 0.0, 2.0, 0.0),
            beam_angle_rad: if self.beam_angle_rad.is_finite() {
                self.beam_angle_rad
            } else {
                0.0
            },
            beam_width: clamp_finite(self.beam_width, 0.004, 0.35, 0.035),
            beam_rgba: sanitize_rgba(self.beam_rgba),
            ring_intensity: clamp_finite(self.ring_intensity, 0.0, 2.0, 0.0),
            ring_radius: clamp_finite(self.ring_radius, 0.0, 2.0, 0.25),
            ring_width: clamp_finite(self.ring_width, 0.01, 0.4, 0.06),
            center_norm: [
                clamp_finite(self.center_norm[0], -0.5, 1.5, 0.5),
                clamp_finite(self.center_norm[1], -0.5, 1.5, 0.5),
            ],
            phase: if self.phase.is_finite() {
                self.phase
            } else {
                0.0
            },
        }
    }

    /// Soften rapid speedline/shockwave flicker under `reduced_motion`.
    pub fn for_reduced_motion(self) -> Self {
        let s = self.sanitized();
        Self {
            speedlines_intensity: s.speedlines_intensity * 0.25,
            ring_intensity: s.ring_intensity * 0.40,
            phase: 0.0,
            ..s
        }
    }

    /// Linearly interpolate between two [`AnimeVfxParams`] values.
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let u = if t.is_finite() { t } else { 0.0 };
        Self {
            speedlines_intensity: lerp(self.speedlines_intensity, other.speedlines_intensity, u),
            speedlines_density: lerp(self.speedlines_density, other.speedlines_density, u),
            speedlines_inner_radius: lerp(
                self.speedlines_inner_radius,
                other.speedlines_inner_radius,
                u,
            ),
            speedlines_rgba: lerp_rgba(self.speedlines_rgba, other.speedlines_rgba, u),
            aura_intensity: lerp(self.aura_intensity, other.aura_intensity, u),
            aura_radius: lerp(self.aura_radius, other.aura_radius, u),
            aura_primary_rgba: lerp_rgba(self.aura_primary_rgba, other.aura_primary_rgba, u),
            aura_secondary_rgba: lerp_rgba(self.aura_secondary_rgba, other.aura_secondary_rgba, u),
            beam_intensity: lerp(self.beam_intensity, other.beam_intensity, u),
            beam_angle_rad: lerp(self.beam_angle_rad, other.beam_angle_rad, u),
            beam_width: lerp(self.beam_width, other.beam_width, u),
            beam_rgba: lerp_rgba(self.beam_rgba, other.beam_rgba, u),
            ring_intensity: lerp(self.ring_intensity, other.ring_intensity, u),
            ring_radius: lerp(self.ring_radius, other.ring_radius, u),
            ring_width: lerp(self.ring_width, other.ring_width, u),
            center_norm: [
                lerp(self.center_norm[0], other.center_norm[0], u),
                lerp(self.center_norm[1], other.center_norm[1], u),
            ],
            phase: lerp(self.phase, other.phase, u),
        }
        .sanitized()
    }
}

/// One timed keyframe in an [`AnimeVfxTrack`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnimeVfxKey {
    /// Shot-local frame time.
    pub frame: f64,
    /// Procedural VFX parameters at [`Self::frame`].
    pub params: AnimeVfxParams,
    /// Interpolation curve to the following keyframe.
    pub curve: Curve,
}

impl AnimeVfxKey {
    /// Construct a VFX keyframe.
    pub const fn new(frame: f64, params: AnimeVfxParams, curve: Curve) -> Self {
        Self {
            frame,
            params,
            curve,
        }
    }
}

/// Keyframed timeline of [`AnimeVfxParams`] over a shot.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AnimeVfxTrack {
    keys: Vec<AnimeVfxKey>,
}

impl AnimeVfxTrack {
    /// Empty track (evaluates to [`AnimeVfxParams::NONE`]).
    pub fn new() -> Self {
        Self { keys: Vec::new() }
    }

    /// Track holding a single constant [`AnimeVfxParams`].
    pub fn constant(params: AnimeVfxParams) -> Self {
        Self::new().with_key(0.0, params, Curve::Hold)
    }

    /// Builder adding a keyframe in sorted frame order.
    pub fn with_key(mut self, frame: f64, params: AnimeVfxParams, curve: Curve) -> Self {
        self.push(AnimeVfxKey::new(frame, params, curve));
        self
    }

    /// Insert a keyframe keeping [`Self::keys`] sorted by frame.
    pub fn push(&mut self, key: AnimeVfxKey) {
        if !key.frame.is_finite() {
            return;
        }
        let pos = self
            .keys
            .partition_point(|existing| existing.frame <= key.frame);
        self.keys.insert(pos, key);
    }

    /// All keyframes in chronological order.
    #[inline]
    pub fn keys(&self) -> &[AnimeVfxKey] {
        &self.keys
    }

    /// Whether the track has no keyframes.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// Number of keyframes stored.
    #[inline]
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// Sample interpolated [`AnimeVfxParams`] at `frame`.
    pub fn sample(&self, frame: f64) -> AnimeVfxParams {
        if self.keys.is_empty() || !frame.is_finite() {
            return AnimeVfxParams::NONE;
        }
        if frame <= self.keys[0].frame || self.keys.len() == 1 {
            return self.keys[0].params.sanitized();
        }
        let last = self.keys.len() - 1;
        if frame >= self.keys[last].frame {
            return self.keys[last].params.sanitized();
        }
        let next_idx = self.keys.partition_point(|k| k.frame <= frame);
        let prev = self.keys[next_idx - 1];
        let next = self.keys[next_idx];
        let span = next.frame - prev.frame;
        if span <= 1.0e-9 {
            return next.params.sanitized();
        }
        let u = ((frame - prev.frame) / span).clamp(0.0, 1.0) as f32;
        let eased = prev.curve.eval(u);
        prev.params.lerp(next.params, eased)
    }
}

/// Parameters for the 3D-to-anime cel/toon shading and Sobel ink-outline pass
/// (`anime_cel3d.wgsl`).
///
/// Transforms a physically based 3D [`rndr_motion::Viewport`] render (including
/// [`rndr_character::Person`] actors) into stylized anime imagery via quantized
/// cel luminance bands, warm/cool color-keyed shadows, Sobel edge-detected ink
/// outlines, saturation punch, and backlit silhouette rim highlights.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cel3dParams {
    /// Blend strength of the overall cel-3D stylization (`0.0` = off / bypass, `1.0` = full anime).
    pub strength: f32,
    /// Number of quantized cel luminance bands (`2.0..=8.0`, default `4.0`).
    pub toon_bands: f32,
    /// Softness of the step transition between cel bands (`0.01..=0.4`, lower = crisper cel edge).
    pub band_softness: f32,
    /// Intensity of Sobel edge-detected ink outlines (`0.0..=1.0`).
    pub ink_strength: f32,
    /// Edge magnitude threshold before an ink outline appears (`0.02..=0.8`).
    pub ink_threshold: f32,
    /// Outline sample radius in logical pixels (`0.5..=4.0`).
    pub ink_thickness: f32,
    /// RGBA color of the detected anime ink outlines.
    pub ink_rgba: [f32; 4],
    /// Cool/colored shadow tint applied to lower luminance cel bands (`a` = tint strength).
    pub shadow_tint_rgba: [f32; 4],
    /// Warm/bright highlight tint applied to top cel bands (`a` = tint strength).
    pub highlight_tint_rgba: [f32; 4],
    /// Backlit rim-highlight amplification along high-contrast bright silhouette edges (`0.0..=1.5`).
    pub rim_boost: f32,
    /// Chroma saturation multiplier for vibrant anime palettes (`0.0..=2.0`, default `1.22`).
    pub saturation_boost: f32,
}

impl Default for Cel3dParams {
    fn default() -> Self {
        Self::GUILTY_ANIME
    }
}

impl Cel3dParams {
    /// Bypass cel-3D stylization completely (raw 3D viewport pixels pass through).
    pub const OFF: Self = Self {
        strength: 0.0,
        toon_bands: 4.0,
        band_softness: 0.06,
        ink_strength: 0.0,
        ink_threshold: 0.14,
        ink_thickness: 1.25,
        ink_rgba: [0.06, 0.04, 0.10, 1.0],
        shadow_tint_rgba: [0.16, 0.10, 0.30, 0.0],
        highlight_tint_rgba: [1.0, 0.94, 0.86, 0.0],
        rim_boost: 0.0,
        saturation_boost: 1.0,
    };

    /// Crisp 4-band fighting-game / modern TV anime look (bold indigo-black ink + vibrant chroma).
    pub const GUILTY_ANIME: Self = Self {
        strength: 1.0,
        toon_bands: 4.0,
        band_softness: 0.055,
        ink_strength: 0.88,
        ink_threshold: 0.13,
        ink_thickness: 1.25,
        ink_rgba: [0.06, 0.04, 0.11, 1.0],
        shadow_tint_rgba: [0.16, 0.10, 0.34, 0.36],
        highlight_tint_rgba: [1.0, 0.94, 0.84, 0.22],
        rim_boost: 0.45,
        saturation_boost: 1.26,
    };

    /// Softer theatrical 5-band painterly anime look with fine warm-sepia ink lines.
    pub const SOFT_THEATRICAL: Self = Self {
        strength: 0.85,
        toon_bands: 5.0,
        band_softness: 0.14,
        ink_strength: 0.62,
        ink_threshold: 0.17,
        ink_thickness: 1.0,
        ink_rgba: [0.14, 0.09, 0.10, 1.0],
        shadow_tint_rgba: [0.18, 0.14, 0.30, 0.24],
        highlight_tint_rgba: [1.0, 0.95, 0.82, 0.25],
        rim_boost: 0.30,
        saturation_boost: 1.15,
    };

    /// High-contrast graphic 3-band noir-manga look with heavy dark ink contours.
    pub const NOIR_MANGA: Self = Self {
        strength: 1.0,
        toon_bands: 3.0,
        band_softness: 0.03,
        ink_strength: 0.98,
        ink_threshold: 0.10,
        ink_thickness: 1.75,
        ink_rgba: [0.02, 0.02, 0.04, 1.0],
        shadow_tint_rgba: [0.08, 0.06, 0.16, 0.50],
        highlight_tint_rgba: [1.0, 0.98, 0.96, 0.30],
        rim_boost: 0.65,
        saturation_boost: 0.55,
    };

    /// Whether the cel-3D GPU pass should execute.
    #[inline]
    pub fn is_active(&self) -> bool {
        self.strength > 1.0e-4
    }

    /// Builder setting [`Self::strength`].
    #[inline]
    pub const fn with_strength(mut self, strength: f32) -> Self {
        self.strength = strength;
        self
    }

    /// Builder setting toon band count and softness.
    #[inline]
    pub const fn with_toon_bands(mut self, bands: f32, softness: f32) -> Self {
        self.toon_bands = bands;
        self.band_softness = softness;
        self
    }

    /// Builder setting Sobel ink outline parameters.
    #[inline]
    pub const fn with_ink(mut self, strength: f32, threshold: f32, thickness: f32) -> Self {
        self.ink_strength = strength;
        self.ink_threshold = threshold;
        self.ink_thickness = thickness;
        self
    }

    /// Sanitize all numeric fields into valid finite GPU ranges.
    pub fn sanitized(self) -> Self {
        Self {
            strength: clamp01(self.strength),
            toon_bands: clamp_finite(self.toon_bands, 2.0, 8.0, 4.0),
            band_softness: clamp_finite(self.band_softness, 0.01, 0.45, 0.06),
            ink_strength: clamp01(self.ink_strength),
            ink_threshold: clamp_finite(self.ink_threshold, 0.02, 0.85, 0.14),
            ink_thickness: clamp_finite(self.ink_thickness, 0.5, 4.0, 1.25),
            ink_rgba: sanitize_rgba(self.ink_rgba),
            shadow_tint_rgba: sanitize_rgba(self.shadow_tint_rgba),
            highlight_tint_rgba: sanitize_rgba(self.highlight_tint_rgba),
            rim_boost: clamp_finite(self.rim_boost, 0.0, 1.5, 0.0),
            saturation_boost: clamp_finite(self.saturation_boost, 0.0, 2.0, 1.0),
        }
    }

    /// Linearly interpolate between two [`Cel3dParams`] values.
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let u = if t.is_finite() { t } else { 0.0 };
        Self {
            strength: lerp(self.strength, other.strength, u),
            toon_bands: lerp(self.toon_bands, other.toon_bands, u),
            band_softness: lerp(self.band_softness, other.band_softness, u),
            ink_strength: lerp(self.ink_strength, other.ink_strength, u),
            ink_threshold: lerp(self.ink_threshold, other.ink_threshold, u),
            ink_thickness: lerp(self.ink_thickness, other.ink_thickness, u),
            ink_rgba: lerp_rgba(self.ink_rgba, other.ink_rgba, u),
            shadow_tint_rgba: lerp_rgba(self.shadow_tint_rgba, other.shadow_tint_rgba, u),
            highlight_tint_rgba: lerp_rgba(self.highlight_tint_rgba, other.highlight_tint_rgba, u),
            rim_boost: lerp(self.rim_boost, other.rim_boost, u),
            saturation_boost: lerp(self.saturation_boost, other.saturation_boost, u),
        }
        .sanitized()
    }
}

/// One timed keyframe in a [`Cel3dTrack`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cel3dKey {
    /// Shot-local frame time.
    pub frame: f64,
    /// Cel-3D parameters at [`Self::frame`].
    pub params: Cel3dParams,
    /// Interpolation curve to the following keyframe.
    pub curve: Curve,
}

impl Cel3dKey {
    /// Construct a cel-3D keyframe.
    pub const fn new(frame: f64, params: Cel3dParams, curve: Curve) -> Self {
        Self {
            frame,
            params,
            curve,
        }
    }
}

/// Keyframed timeline of [`Cel3dParams`] over a hybrid 3D shot.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Cel3dTrack {
    keys: Vec<Cel3dKey>,
}

impl Cel3dTrack {
    /// Empty track (evaluates to [`Cel3dParams::GUILTY_ANIME`]).
    pub fn new() -> Self {
        Self { keys: Vec::new() }
    }

    /// Track holding a single constant [`Cel3dParams`].
    pub fn constant(params: Cel3dParams) -> Self {
        Self::new().with_key(0.0, params, Curve::Hold)
    }

    /// Builder adding a keyframe in sorted frame order.
    pub fn with_key(mut self, frame: f64, params: Cel3dParams, curve: Curve) -> Self {
        self.push(Cel3dKey::new(frame, params, curve));
        self
    }

    /// Insert a keyframe keeping [`Self::keys`] sorted by frame.
    pub fn push(&mut self, key: Cel3dKey) {
        if !key.frame.is_finite() {
            return;
        }
        let pos = self
            .keys
            .partition_point(|existing| existing.frame <= key.frame);
        self.keys.insert(pos, key);
    }

    /// All keyframes in chronological order.
    #[inline]
    pub fn keys(&self) -> &[Cel3dKey] {
        &self.keys
    }

    /// Whether the track has no keyframes.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// Number of keyframes stored.
    #[inline]
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// Sample interpolated [`Cel3dParams`] at `frame`.
    pub fn sample(&self, frame: f64) -> Cel3dParams {
        if self.keys.is_empty() || !frame.is_finite() {
            return Cel3dParams::GUILTY_ANIME;
        }
        if frame <= self.keys[0].frame || self.keys.len() == 1 {
            return self.keys[0].params.sanitized();
        }
        let last = self.keys.len() - 1;
        if frame >= self.keys[last].frame {
            return self.keys[last].params.sanitized();
        }
        let next_idx = self.keys.partition_point(|k| k.frame <= frame);
        let prev = self.keys[next_idx - 1];
        let next = self.keys[next_idx];
        let span = next.frame - prev.frame;
        if span <= 1.0e-9 {
            return next.params.sanitized();
        }
        let u = ((frame - prev.frame) / span).clamp(0.0, 1.0) as f32;
        let eased = prev.curve.eval(u);
        prev.params.lerp(next.params, eased)
    }
}

#[inline]
fn clamp_finite(v: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        fallback
    }
}

#[inline]
fn sanitize_rgba(c: [f32; 4]) -> [f32; 4] {
    [clamp01(c[0]), clamp01(c[1]), clamp01(c[2]), clamp01(c[3])]
}

#[inline]
fn lerp_rgba(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [
        clamp01(lerp(a[0], b[0], t)),
        clamp01(lerp(a[1], b[1], t)),
        clamp01(lerp(a[2], b[2], t)),
        clamp01(lerp(a[3], b[3], t)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn post_params_track_interpolates_sanitizes_and_calms_reduced_motion() {
        let track = AnimePostTrack::new()
            .with_key(0.0, AnimePostParams::CLEAN, Curve::Linear)
            .with_key(10.0, AnimePostParams::IMPACT_SHOCKWAVE, Curve::Linear);

        assert!(!track.sample(0.0).is_active());
        let mid = track.sample(5.0);
        assert!(mid.is_active());
        assert!((mid.shockwave_strength - 0.425).abs() < 1e-4);
        assert!((mid.chromatic_strength - 0.375).abs() < 1e-4);

        let calm = mid.for_reduced_motion();
        assert_eq!(calm.shockwave_strength, 0.0);
        assert_eq!(calm.impact_invert, 0.0);
        assert!(calm.bloom_intensity > 0.0);
    }

    #[test]
    fn vfx_params_track_interpolates_and_roundtrips_json() {
        let track = AnimeVfxTrack::new()
            .with_key(0.0, AnimeVfxParams::NONE, Curve::Linear)
            .with_key(8.0, AnimeVfxParams::KI_CHARGE, Curve::ANIME_SNAP)
            .with_key(16.0, AnimeVfxParams::ENERGY_BEAM, Curve::Linear);

        assert!(!track.sample(0.0).is_active());
        let peak = track.sample(8.0);
        assert!(peak.aura_intensity > 0.9);
        assert!(track.sample(16.0).beam_intensity > 1.0);

        let json = serde_json::to_string(&track).expect("serialize AnimeVfxTrack");
        let back: AnimeVfxTrack = serde_json::from_str(&json).expect("deserialize AnimeVfxTrack");
        assert_eq!(back, track);
    }
}
