//! Niagara-style GPU-ready particle emitters with curves, turbulence, floor bounce, and VFX presets.
//!
//! This module is completely GPU-free and emits directly into [`Spark`] buffers so the same
//! deterministic particle simulation drives headless tests, offline exports, and live viewports.

use std::f32::consts::{PI, TAU};

use glam::Vec3;
use rndr_core::Color;

use crate::{Spark, Speck};

/// Geometric volume or surface over which newly spawned particles are distributed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum EmitterShape {
    /// Emits from a single point at [`ParticleEmitter::origin`].
    #[default]
    Point,
    /// Emits uniformly within a sphere of the given radial `extent`.
    Sphere {
        /// Maximum radial extent of the sphere from the emitter origin.
        extent: f32,
    },
    /// Emits uniformly within an axis-aligned box centered at the emitter origin.
    Box {
        /// Half-size of the box along the X, Y, and Z axes.
        half_extents: Vec3,
    },
    /// Emits from a circular base disk into directions spread within a cone around the emitter axis.
    Cone {
        /// Cone half-angle in radians (`0.0` is a narrow beam, `PI / 2` is a hemisphere).
        half_angle: f32,
        /// Maximum radial extent of the cone's circular base disk.
        base_extent: f32,
    },
    /// Emits along a circle in the plane perpendicular to the emitter axis with tangential swirl.
    Ring {
        /// Radial extent of the ring from the emitter origin.
        extent: f32,
    },
}

/// A colour keyframe positioned at normalized particle age `t` in `0.0..=1.0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorStop {
    /// Normalized particle lifetime position in `0.0..=1.0`.
    pub t: f32,
    /// Colour and straight alpha at this keyframe.
    pub color: Color,
}

/// Multi-stop RGBA colour gradient evaluated smoothly over a particle's normalized lifetime.
#[derive(Clone, Debug, PartialEq)]
pub struct ColorGradient {
    /// Keyframe stops sorted in ascending order of [`ColorStop::t`].
    pub stops: Vec<ColorStop>,
}

impl Default for ColorGradient {
    fn default() -> Self {
        Self::constant(Color::WHITE)
    }
}

impl ColorGradient {
    /// Creates a gradient from `stops`, sorting them in ascending order of `t`.
    pub fn new(mut stops: Vec<ColorStop>) -> Self {
        stops.sort_by(|a, b| a.t.total_cmp(&b.t));
        Self { stops }
    }

    /// Creates a single-stop constant colour gradient.
    pub fn constant(color: Color) -> Self {
        Self {
            stops: vec![ColorStop { t: 0.0, color }],
        }
    }

    /// Samples the gradient at normalized lifetime `t` (clamped to `0.0..=1.0`) with smooth RGBA
    /// linear interpolation.
    pub fn sample(&self, t: f32) -> Color {
        if self.stops.is_empty() {
            return Color::WHITE;
        }
        let t = if t.is_finite() {
            t.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if self.stops.len() == 1 {
            return clamp_color(self.stops[0].color);
        }

        // Fast path when stops remain sorted (always true via `ColorGradient::new`).
        if self.stops.windows(2).all(|w| w[0].t <= w[1].t) {
            if t <= self.stops[0].t {
                return clamp_color(self.stops[0].color);
            }
            let last = self.stops.len() - 1;
            if t >= self.stops[last].t {
                return clamp_color(self.stops[last].color);
            }
            for pair in self.stops.windows(2) {
                let a = pair[0];
                let b = pair[1];
                if t <= b.t {
                    return lerp_color_stops(a, b, t);
                }
            }
            return clamp_color(self.stops[last].color);
        }

        // Fallback if a caller mutated `self.stops` out of order.
        let mut sorted = self.stops.clone();
        sorted.sort_by(|a, b| a.t.total_cmp(&b.t));
        if t <= sorted[0].t {
            return clamp_color(sorted[0].color);
        }
        let last = sorted.len() - 1;
        if t >= sorted[last].t {
            return clamp_color(sorted[last].color);
        }
        for pair in sorted.windows(2) {
            if t <= pair[1].t {
                return lerp_color_stops(pair[0], pair[1], t);
            }
        }
        clamp_color(sorted[last].color)
    }
}

/// A particle size keyframe positioned at normalized particle age `t` in `0.0..=1.0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SizeStop {
    /// Normalized particle lifetime position in `0.0..=1.0`.
    pub t: f32,
    /// Particle billboard size in world units at this keyframe.
    pub size: f32,
}

/// Piecewise-linear size curve evaluated over a particle's normalized lifetime.
#[derive(Clone, Debug, PartialEq)]
pub struct SizeCurve {
    /// Keyframe stops sorted in ascending order of [`SizeStop::t`].
    pub stops: Vec<SizeStop>,
}

impl Default for SizeCurve {
    fn default() -> Self {
        Self::constant(0.1)
    }
}

impl SizeCurve {
    /// Creates a size curve from `stops`, sorting them in ascending order of `t`.
    pub fn new(mut stops: Vec<SizeStop>) -> Self {
        stops.sort_by(|a, b| a.t.total_cmp(&b.t));
        Self { stops }
    }

    /// Creates a constant size curve.
    pub fn constant(size: f32) -> Self {
        Self {
            stops: vec![SizeStop { t: 0.0, size }],
        }
    }

    /// Samples the curve at normalized lifetime `t` (clamped to `0.0..=1.0`) with linear
    /// interpolation, clamping non-finite or negative values to `0.0`.
    pub fn sample(&self, t: f32) -> f32 {
        if self.stops.is_empty() {
            return 0.0;
        }
        let t = if t.is_finite() {
            t.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if self.stops.len() == 1 {
            return sanitize_size(self.stops[0].size);
        }

        if self.stops.windows(2).all(|w| w[0].t <= w[1].t) {
            if t <= self.stops[0].t {
                return sanitize_size(self.stops[0].size);
            }
            let last = self.stops.len() - 1;
            if t >= self.stops[last].t {
                return sanitize_size(self.stops[last].size);
            }
            for pair in self.stops.windows(2) {
                if t <= pair[1].t {
                    return lerp_size_stops(pair[0], pair[1], t);
                }
            }
            return sanitize_size(self.stops[last].size);
        }

        let mut sorted = self.stops.clone();
        sorted.sort_by(|a, b| a.t.total_cmp(&b.t));
        if t <= sorted[0].t {
            return sanitize_size(sorted[0].size);
        }
        let last = sorted.len() - 1;
        if t >= sorted[last].t {
            return sanitize_size(sorted[last].size);
        }
        for pair in sorted.windows(2) {
            if t <= pair[1].t {
                return lerp_size_stops(pair[0], pair[1], t);
            }
        }
        sanitize_size(sorted[last].size)
    }
}

/// A scheduled one-shot burst of particles fired when simulation time crosses [`Self::time`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParticleBurst {
    /// Simulation timestamp in seconds at which the burst triggers.
    pub time: f32,
    /// Number of particles to emit in this burst.
    pub count: u32,
}

/// Configuration for a Niagara-style particle emitter.
#[derive(Clone, Debug, PartialEq)]
pub struct ParticleEmitter {
    /// World-space emission origin.
    pub origin: Vec3,
    /// Base emission axis (safely normalized during spawning; falls back to `+Y`).
    pub direction: Vec3,
    /// Geometric volume or surface over which newly spawned particles are distributed.
    pub shape: EmitterShape,
    /// Continuous emission rate in particles per second.
    pub rate: f32,
    /// Scheduled one-shot bursts triggered as simulation time crosses each burst timestamp.
    pub bursts: Vec<ParticleBurst>,
    /// Maximum number of simultaneously alive particles owned by this emitter.
    pub max_particles: usize,
    /// Inclusive `[min, max]` lifetime range in seconds.
    pub lifetime: [f32; 2],
    /// Inclusive `[min, max]` initial speed range in world units per second.
    pub speed: [f32; 2],
    /// Constant acceleration vector (e.g. gravity or upward buoyancy) in world units/sec².
    pub gravity: Vec3,
    /// Exponential velocity damping coefficient (`velocity *= exp(-drag * dt)`).
    pub drag: f32,
    /// Strength of the divergence-free 3D procedural curl turbulence acceleration.
    pub turbulence: f32,
    /// Spatial frequency of the 3D curl turbulence field.
    pub turbulence_freq: f32,
    /// Optional horizontal floor height (`Y`) used for bounce collisions.
    pub floor_y: Option<f32>,
    /// Vertical velocity restitution factor on floor contact (`0.0..=1.0`).
    pub restitution: f32,
    /// Horizontal velocity friction fraction applied on floor contact (`0.0..=1.0`).
    pub floor_friction: f32,
    /// Colour and alpha gradient sampled over normalized particle lifetime (`0.0..=1.0`).
    pub color_over_life: ColorGradient,
    /// Billboard size curve sampled over normalized particle lifetime (`0.0..=1.0`).
    pub size_over_life: SizeCurve,
    /// Emissive glow intensity forwarded to [`Spark::glow`] (`0.0` lit, `1.0` self-lit).
    pub glow: f32,
    /// Billboard sprite shape forwarded to [`Spark::speck`].
    pub speck: Speck,
    /// Inclusive `[min, max]` angular spin rate in radians per second.
    pub spin: [f32; 2],
    /// Deterministic PRNG seed for this emitter.
    pub seed: u64,
    /// Whether continuous rate and scheduled burst emission are enabled.
    pub enabled: bool,
}

impl Default for ParticleEmitter {
    fn default() -> Self {
        Self {
            origin: Vec3::ZERO,
            direction: Vec3::Y,
            shape: EmitterShape::Point,
            rate: 20.0,
            bursts: Vec::new(),
            max_particles: 256,
            lifetime: [0.8, 1.4],
            speed: [1.0, 2.0],
            gravity: Vec3::ZERO,
            drag: 0.0,
            turbulence: 0.0,
            turbulence_freq: 1.0,
            floor_y: None,
            restitution: 0.5,
            floor_friction: 0.2,
            color_over_life: ColorGradient::constant(Color::WHITE),
            size_over_life: SizeCurve::constant(0.1),
            glow: 0.5,
            speck: Speck::Soft,
            spin: [0.0, 0.0],
            seed: 0x9E37_79B9_7F4A_7C15,
            enabled: true,
        }
    }
}

impl ParticleEmitter {
    /// Preset: warm glowing fire embers rising with curl turbulence and fading yellow → orange →
    /// red → transparent.
    pub fn fire(origin: Vec3) -> Self {
        Self {
            origin,
            direction: Vec3::Y,
            shape: EmitterShape::Cone {
                half_angle: 0.35,
                base_extent: 0.14,
            },
            rate: 48.0,
            bursts: Vec::new(),
            max_particles: 256,
            lifetime: [0.6, 1.35],
            speed: [1.2, 2.6],
            gravity: Vec3::new(0.0, 1.6, 0.0),
            drag: 1.1,
            turbulence: 2.2,
            turbulence_freq: 1.8,
            floor_y: None,
            restitution: 0.2,
            floor_friction: 0.3,
            color_over_life: ColorGradient::new(vec![
                ColorStop {
                    t: 0.0,
                    color: Color::rgb(1.0, 0.94, 0.55), // design-lint: Particle preset colour.
                },
                ColorStop {
                    t: 0.25,
                    color: Color::rgb(1.0, 0.56, 0.12), // design-lint: Particle preset colour.
                },
                ColorStop {
                    t: 0.65,
                    color: Color::rgb(0.86, 0.16, 0.04).with_alpha(0.75), // design-lint: Particle preset colour.
                },
                ColorStop {
                    t: 1.0,
                    color: Color::rgb(0.25, 0.04, 0.02).with_alpha(0.0), // design-lint: Particle preset colour.
                },
            ]),
            size_over_life: SizeCurve::new(vec![
                SizeStop { t: 0.0, size: 0.07 },
                SizeStop { t: 0.2, size: 0.16 },
                SizeStop { t: 0.7, size: 0.12 },
                SizeStop { t: 1.0, size: 0.02 },
            ]),
            glow: 1.0,
            speck: Speck::Soft,
            spin: [-1.5, 1.5],
            seed: 0xF1AE_0001_5EED_0001,
            enabled: true,
        }
    }

    /// Preset: soft scene-lit expanding smoke plumes drifting gently upward with air drag.
    pub fn smoke(origin: Vec3) -> Self {
        Self {
            origin,
            direction: Vec3::Y,
            shape: EmitterShape::Cone {
                half_angle: 0.45,
                base_extent: 0.18,
            },
            rate: 18.0,
            bursts: Vec::new(),
            max_particles: 180,
            lifetime: [2.0, 3.8],
            speed: [0.6, 1.3],
            gravity: Vec3::new(0.0, 0.45, 0.0),
            drag: 0.85,
            turbulence: 1.1,
            turbulence_freq: 0.75,
            floor_y: None,
            restitution: 0.0,
            floor_friction: 0.5,
            color_over_life: ColorGradient::new(vec![
                ColorStop {
                    t: 0.0,
                    color: Color::rgb(0.62, 0.64, 0.68).with_alpha(0.12), // design-lint: Particle preset colour.
                },
                ColorStop {
                    t: 0.18,
                    color: Color::rgb(0.58, 0.60, 0.64).with_alpha(0.52), // design-lint: Particle preset colour.
                },
                ColorStop {
                    t: 0.65,
                    color: Color::rgb(0.45, 0.47, 0.52).with_alpha(0.32), // design-lint: Particle preset colour.
                },
                ColorStop {
                    t: 1.0,
                    color: Color::rgb(0.35, 0.37, 0.42).with_alpha(0.0), // design-lint: Particle preset colour.
                },
            ]),
            size_over_life: SizeCurve::new(vec![
                SizeStop { t: 0.0, size: 0.12 },
                SizeStop { t: 0.4, size: 0.32 },
                SizeStop { t: 1.0, size: 0.62 },
            ]),
            glow: 0.0,
            speck: Speck::Soft,
            spin: [-0.7, 0.7],
            seed: 0x5A0C_0002_5EED_0002,
            enabled: true,
        }
    }

    /// Preset: high-velocity glowing star sparks pulled by gravity with lively floor bounces.
    pub fn sparks_shower(origin: Vec3) -> Self {
        Self {
            origin,
            direction: Vec3::Y,
            shape: EmitterShape::Cone {
                half_angle: 0.65,
                base_extent: 0.04,
            },
            rate: 55.0,
            bursts: vec![ParticleBurst {
                time: 0.0,
                count: 24,
            }],
            max_particles: 320,
            lifetime: [0.7, 1.6],
            speed: [4.5, 8.5],
            gravity: Vec3::new(0.0, -9.81, 0.0),
            drag: 0.35,
            turbulence: 0.6,
            turbulence_freq: 2.5,
            floor_y: Some(origin.y.min(0.0)),
            restitution: 0.62,
            floor_friction: 0.25,
            color_over_life: ColorGradient::new(vec![
                ColorStop {
                    t: 0.0,
                    color: Color::rgb(1.0, 0.97, 0.85), // design-lint: Particle preset colour.
                },
                ColorStop {
                    t: 0.3,
                    color: Color::rgb(1.0, 0.78, 0.24), // design-lint: Particle preset colour.
                },
                ColorStop {
                    t: 0.75,
                    color: Color::rgb(1.0, 0.38, 0.08).with_alpha(0.85), // design-lint: Particle preset colour.
                },
                ColorStop {
                    t: 1.0,
                    color: Color::rgb(0.65, 0.12, 0.02).with_alpha(0.0), // design-lint: Particle preset colour.
                },
            ]),
            size_over_life: SizeCurve::new(vec![
                SizeStop { t: 0.0, size: 0.09 },
                SizeStop {
                    t: 0.25,
                    size: 0.075,
                },
                SizeStop {
                    t: 1.0,
                    size: 0.015,
                },
            ]),
            glow: 1.0,
            speck: Speck::Star,
            spin: [-6.0, 6.0],
            seed: 0x5BA2_0003_5EED_0003,
            enabled: true,
        }
    }

    /// Preset: ring emitter of swirling cyan-to-violet glowing star motes.
    pub fn magic_vortex(origin: Vec3) -> Self {
        Self {
            origin,
            direction: Vec3::Y,
            shape: EmitterShape::Ring { extent: 0.75 },
            rate: 60.0,
            bursts: Vec::new(),
            max_particles: 320,
            lifetime: [1.1, 2.1],
            speed: [1.6, 2.8],
            gravity: Vec3::new(0.0, 0.6, 0.0),
            drag: 0.45,
            turbulence: 2.8,
            turbulence_freq: 1.4,
            floor_y: None,
            restitution: 0.4,
            floor_friction: 0.2,
            color_over_life: ColorGradient::new(vec![
                ColorStop {
                    t: 0.0,
                    color: Color::rgb(0.22, 0.95, 1.0).with_alpha(0.2), // design-lint: Particle preset colour.
                },
                ColorStop {
                    t: 0.18,
                    color: Color::rgb(0.22, 0.95, 1.0), // design-lint: Particle preset colour.
                },
                ColorStop {
                    t: 0.55,
                    color: Color::rgb(0.62, 0.32, 1.0).with_alpha(0.9), // design-lint: Particle preset colour.
                },
                ColorStop {
                    t: 1.0,
                    color: Color::rgb(0.32, 0.12, 0.85).with_alpha(0.0), // design-lint: Particle preset colour.
                },
            ]),
            size_over_life: SizeCurve::new(vec![
                SizeStop { t: 0.0, size: 0.04 },
                SizeStop {
                    t: 0.25,
                    size: 0.11,
                },
                SizeStop { t: 0.8, size: 0.08 },
                SizeStop { t: 1.0, size: 0.01 },
            ]),
            glow: 1.0,
            speck: Speck::Star,
            spin: [-4.5, 4.5],
            seed: 0xA61C_0004_5EED_0004,
            enabled: true,
        }
    }

    /// Preset: box emitter of tumbling [`Speck::Flake`] snow drifting gently downward with
    /// curl turbulence.
    pub fn snow(origin: Vec3, extent: f32) -> Self {
        let half = if extent.is_finite() {
            extent.abs()
        } else {
            1.0
        };
        Self {
            origin,
            direction: Vec3::NEG_Y,
            shape: EmitterShape::Box {
                half_extents: Vec3::new(half, (half * 0.15).max(0.1), half),
            },
            rate: 45.0,
            bursts: Vec::new(),
            max_particles: 400,
            lifetime: [3.5, 6.0],
            speed: [0.4, 0.9],
            gravity: Vec3::new(0.0, -0.45, 0.0),
            drag: 1.4,
            turbulence: 1.35,
            turbulence_freq: 0.65,
            floor_y: Some(0.0),
            restitution: 0.0,
            floor_friction: 0.95,
            color_over_life: ColorGradient::new(vec![
                ColorStop {
                    t: 0.0,
                    color: Color::rgb(0.95, 0.98, 1.0).with_alpha(0.2), // design-lint: Particle preset colour.
                },
                ColorStop {
                    t: 0.15,
                    color: Color::rgb(0.95, 0.98, 1.0).with_alpha(0.92), // design-lint: Particle preset colour.
                },
                ColorStop {
                    t: 0.85,
                    color: Color::rgb(0.90, 0.95, 1.0).with_alpha(0.85), // design-lint: Particle preset colour.
                },
                ColorStop {
                    t: 1.0,
                    color: Color::rgb(0.88, 0.94, 1.0).with_alpha(0.0), // design-lint: Particle preset colour.
                },
            ]),
            size_over_life: SizeCurve::new(vec![
                SizeStop { t: 0.0, size: 0.04 },
                SizeStop { t: 0.2, size: 0.07 },
                SizeStop {
                    t: 0.85,
                    size: 0.065,
                },
                SizeStop { t: 1.0, size: 0.01 },
            ]),
            glow: 0.15,
            speck: Speck::Flake,
            spin: [-2.8, 2.8],
            seed: 0x5A0E_0005_5EED_0005,
            enabled: true,
        }
    }
}

/// Live simulation state of a single particle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Particle {
    /// Current world-space position.
    pub position: Vec3,
    /// Current world-space velocity in units per second.
    pub velocity: Vec3,
    /// Elapsed lifetime since spawn in seconds.
    pub age: f32,
    /// Total lifetime in seconds before retirement.
    pub lifetime: f32,
    /// Per-particle size multiplier applied to [`ParticleEmitter::size_over_life`].
    pub size_scale: f32,
    /// Current billboard rotation angle in radians.
    pub turn: f32,
    /// Angular spin velocity in radians per second.
    pub spin: f32,
    /// Deterministic per-particle phase offset for turbulence sampling.
    pub seed_offset: f32,
}

/// Deterministic SplitMix64 PRNG owned independently by each emitter.
#[derive(Clone, Copy, Debug)]
struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Returns a uniform float in `[0.0, 1.0)`.
    fn next_f32(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) * (1.0 / ((1u32 << 24) as f32))
    }

    /// Returns a uniform float within `[min, max]`, handling reversed endpoints safely.
    fn range_f32(&mut self, bounds: [f32; 2]) -> f32 {
        let a = if bounds[0].is_finite() {
            bounds[0]
        } else {
            0.0
        };
        let b = if bounds[1].is_finite() { bounds[1] } else { a };
        let lo = a.min(b);
        let hi = a.max(b);
        lo + (hi - lo) * self.next_f32()
    }
}

#[derive(Clone, Debug)]
struct EmitterState {
    emitter: ParticleEmitter,
    particles: Vec<Particle>,
    rng: SplitMix64,
    spawn_accum: f32,
    age: f32,
    has_stepped: bool,
}

impl EmitterState {
    fn new(emitter: ParticleEmitter) -> Self {
        let rng = SplitMix64::new(emitter.seed);
        let cap = emitter.max_particles.min(1024);
        Self {
            emitter,
            particles: Vec::with_capacity(cap),
            rng,
            spawn_accum: 0.0,
            age: 0.0,
            has_stepped: false,
        }
    }

    fn reset(&mut self) {
        self.particles.clear();
        self.spawn_accum = 0.0;
        self.age = 0.0;
        self.has_stepped = false;
        self.rng = SplitMix64::new(self.emitter.seed);
    }

    fn spawn_count(&mut self, count: u32) {
        if self.emitter.max_particles == 0 || count == 0 {
            return;
        }
        let available = self
            .emitter
            .max_particles
            .saturating_sub(self.particles.len());
        let to_spawn = (count as usize).min(available);
        for _ in 0..to_spawn {
            let particle = self.spawn_one();
            self.particles.push(particle);
        }
    }

    fn spawn_one(&mut self) -> Particle {
        let (offset, dir) = sample_shape(self.emitter.shape, self.emitter.direction, &mut self.rng);
        let speed = self.rng.range_f32(self.emitter.speed);
        let lifetime = self.rng.range_f32(self.emitter.lifetime).max(1e-4);
        let size_scale = 0.85 + 0.30 * self.rng.next_f32();
        let spin = self.rng.range_f32(self.emitter.spin);
        let turn = self.rng.next_f32() * TAU;
        let seed_offset = self.rng.next_f32() * 100.0;

        let origin = if self.emitter.origin.is_finite() {
            self.emitter.origin
        } else {
            Vec3::ZERO
        };
        let mut position = origin + offset;
        if let Some(floor_y) = self.emitter.floor_y {
            if floor_y.is_finite() && position.y < floor_y {
                position.y = floor_y;
            }
        }

        Particle {
            position,
            velocity: dir * speed,
            age: 0.0,
            lifetime,
            size_scale,
            turn,
            spin,
            seed_offset,
        }
    }
}

/// Multi-emitter deterministic particle simulation system emitting [`Spark`] billboards.
#[derive(Clone, Debug, Default)]
pub struct ParticleSystem {
    emitters: Vec<EmitterState>,
    time: f32,
}

impl ParticleSystem {
    /// Creates an empty particle system with no emitters.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a particle system pre-populated with a single emitter.
    pub fn with_emitter(emitter: ParticleEmitter) -> Self {
        let mut sys = Self::new();
        sys.add_emitter(emitter);
        sys
    }

    /// Adds an emitter to the system and returns its stable index.
    pub fn add_emitter(&mut self, emitter: ParticleEmitter) -> usize {
        let idx = self.emitters.len();
        self.emitters.push(EmitterState::new(emitter));
        idx
    }

    /// Returns a shared reference to the emitter at `idx`, if it exists.
    pub fn emitter(&self, idx: usize) -> Option<&ParticleEmitter> {
        self.emitters.get(idx).map(|s| &s.emitter)
    }

    /// Returns a mutable reference to the emitter at `idx`, if it exists.
    pub fn emitter_mut(&mut self, idx: usize) -> Option<&mut ParticleEmitter> {
        self.emitters.get_mut(idx).map(|s| &mut s.emitter)
    }

    /// Returns the live particles currently owned by emitter `idx`, if it exists.
    pub fn particles(&self, idx: usize) -> Option<&[Particle]> {
        self.emitters.get(idx).map(|s| s.particles.as_slice())
    }

    /// Advances all emitters and particles by `dt` seconds.
    ///
    /// Non-positive or non-finite time steps are safely ignored.
    pub fn step(&mut self, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }

        let next_time = self.time + dt;
        self.time = next_time;

        for state in &mut self.emitters {
            let emitter_prev = state.age;
            let emitter_next = emitter_prev + dt;
            let emitter_first_step = !state.has_stepped;
            state.age = emitter_next;
            state.has_stepped = true;

            // Respect capacity immediately if `max_particles` was reduced externally.
            if state.particles.len() > state.emitter.max_particles {
                state.particles.truncate(state.emitter.max_particles);
            }

            let gravity = if state.emitter.gravity.is_finite() {
                state.emitter.gravity
            } else {
                Vec3::ZERO
            };
            let drag = if state.emitter.drag.is_finite() && state.emitter.drag > 0.0 {
                state.emitter.drag
            } else {
                0.0
            };
            let drag_factor = if drag > 0.0 { (-drag * dt).exp() } else { 1.0 };
            let turb_strength = if state.emitter.turbulence.is_finite() {
                state.emitter.turbulence
            } else {
                0.0
            };
            let turb_freq = if state.emitter.turbulence_freq.is_finite() {
                state.emitter.turbulence_freq
            } else {
                1.0
            };
            let floor_y = state.emitter.floor_y.filter(|y| y.is_finite());
            let restitution = if state.emitter.restitution.is_finite() {
                state.emitter.restitution.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let floor_friction = if state.emitter.floor_friction.is_finite() {
                state.emitter.floor_friction.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let xz_damp = 1.0 - floor_friction;

            // Integrate existing particles and retire expired ones.
            state.particles.retain_mut(|p| {
                p.age += dt;
                if !p.age.is_finite() || p.age >= p.lifetime {
                    return false;
                }

                p.velocity += gravity * dt;

                if turb_strength != 0.0 {
                    let curl = curl_turbulence(p.position, turb_freq, next_time, p.seed_offset);
                    p.velocity += curl * (turb_strength * dt);
                }

                if drag > 0.0 {
                    p.velocity *= drag_factor;
                }

                p.position += p.velocity * dt;
                p.turn += p.spin * dt;

                if let Some(fy) = floor_y {
                    if p.position.y < fy {
                        p.position.y = fy;
                        if p.velocity.y < 0.0 {
                            p.velocity.y = -p.velocity.y * restitution;
                        }
                        p.velocity.x *= xz_damp;
                        p.velocity.z *= xz_damp;
                    }
                }

                p.position.is_finite() && p.velocity.is_finite() && p.turn.is_finite()
            });

            // Spawn new continuous rate and scheduled burst particles when enabled.
            if state.emitter.enabled && state.emitter.max_particles > 0 {
                if state.emitter.rate.is_finite() && state.emitter.rate > 0.0 {
                    state.spawn_accum += state.emitter.rate * dt;
                    let count = state.spawn_accum.floor();
                    if count >= 1.0 {
                        state.spawn_accum -= count;
                        let count_u32 = count.min(u32::MAX as f32) as u32;
                        state.spawn_count(count_u32);
                    }
                }

                let mut burst_total: u32 = 0;
                for burst in &state.emitter.bursts {
                    if !burst.time.is_finite() {
                        continue;
                    }
                    let crossed = (burst.time > emitter_prev && burst.time <= emitter_next)
                        || (emitter_first_step && burst.time == 0.0);
                    if crossed {
                        burst_total = burst_total.saturating_add(burst.count);
                    }
                }
                if burst_total > 0 {
                    state.spawn_count(burst_total);
                }
            }
        }
    }

    /// Immediately spawns up to `count` particles from emitter `emitter_idx` (respecting
    /// `max_particles`), useful for sequencer cues or collision impacts.
    pub fn burst(&mut self, emitter_idx: usize, count: u32) {
        if let Some(state) = self.emitters.get_mut(emitter_idx) {
            state.spawn_count(count);
        }
    }

    /// Resets simulation time to `0.0`, clears all active particles, and re-seeds every emitter's
    /// PRNG from its configured [`ParticleEmitter::seed`].
    pub fn reset(&mut self) {
        self.time = 0.0;
        for state in &mut self.emitters {
            state.reset();
        }
    }

    /// Returns the total number of currently alive particles across all emitters.
    pub fn active_count(&self) -> usize {
        self.emitters.iter().map(|s| s.particles.len()).sum()
    }

    /// Returns the elapsed simulation time in seconds.
    pub fn time(&self) -> f32 {
        self.time
    }

    /// Evaluates colour and size curves for every alive particle and appends valid, finite
    /// [`Spark`] billboards directly into `out`, skipping zero-alpha or zero-size particles.
    pub fn emit_sparks(&self, out: &mut Vec<Spark>) {
        let total = self.active_count();
        out.reserve(total);

        for state in &self.emitters {
            let glow = if state.emitter.glow.is_finite() {
                state.emitter.glow.max(0.0)
            } else {
                0.0
            };
            let speck = state.emitter.speck;

            for p in &state.particles {
                if !p.position.is_finite() || !p.turn.is_finite() || p.lifetime <= 0.0 {
                    continue;
                }
                let t = (p.age / p.lifetime).clamp(0.0, 1.0);
                let color = state.emitter.color_over_life.sample(t);
                if !color.a.is_finite() || color.a <= 0.0 {
                    continue;
                }
                let size = state.emitter.size_over_life.sample(t) * p.size_scale;
                if !size.is_finite() || size <= 0.0 {
                    continue;
                }
                if !color.r.is_finite() || !color.g.is_finite() || !color.b.is_finite() {
                    continue;
                }

                out.push(Spark {
                    at: p.position,
                    size,
                    color,
                    glow,
                    speck,
                    turn: p.turn,
                });
            }
        }
    }

    /// Collects all currently visible [`Spark`] billboards into a new vector.
    pub fn sparks(&self) -> Vec<Spark> {
        let mut out = Vec::with_capacity(self.active_count());
        self.emit_sparks(&mut out);
        out
    }
}

/// Builds a right-handed orthonormal basis `(tangent, bitangent, axis)` around `dir`.
fn orthonormal_basis(dir: Vec3) -> (Vec3, Vec3, Vec3) {
    let axis = if dir.is_finite() && dir.length_squared() > 1e-10 {
        dir.normalize()
    } else {
        Vec3::Y
    };
    let helper = if axis.y.abs() < 0.99 {
        Vec3::Y
    } else {
        Vec3::X
    };
    let tangent = helper.cross(axis).normalize();
    let bitangent = axis.cross(tangent);
    (tangent, bitangent, axis)
}

/// Samples a local spawn offset and unit launch direction for `shape`.
fn sample_shape(shape: EmitterShape, direction: Vec3, rng: &mut SplitMix64) -> (Vec3, Vec3) {
    let has_direction = direction.is_finite() && direction.length_squared() > 1e-10;
    let (tangent, bitangent, axis) = orthonormal_basis(direction);

    match shape {
        EmitterShape::Point => (Vec3::ZERO, axis),
        EmitterShape::Sphere { extent } => {
            let z = 2.0 * rng.next_f32() - 1.0;
            let phi = rng.next_f32() * TAU;
            let sin_theta = (1.0 - z * z).max(0.0).sqrt();
            let unit = Vec3::new(sin_theta * phi.cos(), z, sin_theta * phi.sin());
            let max_extent = if extent.is_finite() {
                extent.max(0.0)
            } else {
                0.0
            };
            let dist = max_extent * rng.next_f32().cbrt();
            let dir = if has_direction { axis } else { unit };
            (unit * dist, dir)
        }
        EmitterShape::Box { half_extents } => {
            let hx = if half_extents.x.is_finite() {
                half_extents.x.abs()
            } else {
                0.0
            };
            let hy = if half_extents.y.is_finite() {
                half_extents.y.abs()
            } else {
                0.0
            };
            let hz = if half_extents.z.is_finite() {
                half_extents.z.abs()
            } else {
                0.0
            };
            let offset = Vec3::new(
                (rng.next_f32() * 2.0 - 1.0) * hx,
                (rng.next_f32() * 2.0 - 1.0) * hy,
                (rng.next_f32() * 2.0 - 1.0) * hz,
            );
            (offset, axis)
        }
        EmitterShape::Cone {
            half_angle,
            base_extent,
        } => {
            let base_phi = rng.next_f32() * TAU;
            let max_base = if base_extent.is_finite() {
                base_extent.max(0.0)
            } else {
                0.0
            };
            let base_dist = max_base * rng.next_f32().sqrt();
            let offset = (tangent * base_phi.cos() + bitangent * base_phi.sin()) * base_dist;

            let clamped_angle = if half_angle.is_finite() {
                half_angle.clamp(0.0, PI)
            } else {
                0.0
            };
            let cos_max = clamped_angle.cos();
            let cos_theta = 1.0 - rng.next_f32() * (1.0 - cos_max);
            let sin_theta = (1.0 - cos_theta * cos_theta).max(0.0).sqrt();
            let dir_phi = rng.next_f32() * TAU;
            let dir = (tangent * (sin_theta * dir_phi.cos())
                + bitangent * (sin_theta * dir_phi.sin())
                + axis * cos_theta)
                .normalize_or_zero();
            (
                offset,
                if dir.length_squared() > 0.0 {
                    dir
                } else {
                    axis
                },
            )
        }
        EmitterShape::Ring { extent } => {
            let phi = rng.next_f32() * TAU;
            let radial = tangent * phi.cos() + bitangent * phi.sin();
            let max_extent = if extent.is_finite() {
                extent.max(0.0)
            } else {
                0.0
            };
            let offset = radial * max_extent;
            let swirl = axis.cross(radial);
            let dir = if has_direction {
                (axis * 0.65 + swirl * 0.76).normalize()
            } else {
                swirl.normalize()
            };
            (offset, dir)
        }
    }
}

/// Evaluates an analytic divergence-free 3D curl field (`div(curl(Psi)) == 0`) from a multi-octave
/// trigonometric vector potential `Psi(q)`.
fn curl_turbulence(position: Vec3, freq: f32, time: f32, seed_offset: f32) -> Vec3 {
    let f = if freq.is_finite() { freq } else { 1.0 };
    let q =
        position * f + Vec3::new(0.0, -time * 0.35, time * 0.25) + Vec3::splat(seed_offset * 0.07);

    let grad_x = potential_grad(
        q,
        [
            (Vec3::new(0.61, 1.13, 0.79), 0.70, 0.3),
            (Vec3::new(-1.37, 0.89, 1.91), 0.35, 1.7),
        ],
    );
    let grad_y = potential_grad(
        q,
        [
            (Vec3::new(0.83, 0.59, 1.19), 0.70, 2.4),
            (Vec3::new(1.73, -1.27, 0.71), 0.35, 3.9),
        ],
    );
    let grad_z = potential_grad(
        q,
        [
            (Vec3::new(1.07, 0.73, 0.67), 0.70, 4.6),
            (Vec3::new(0.97, 1.81, -1.43), 0.35, 5.2),
        ],
    );

    Vec3::new(
        grad_z.y - grad_y.z,
        grad_x.z - grad_z.x,
        grad_y.x - grad_x.y,
    )
}

/// Analytic gradient of `sum_i amp_i * sin(k_i . q + phase_i)`.
#[inline]
fn potential_grad(q: Vec3, waves: [(Vec3, f32, f32); 2]) -> Vec3 {
    let mut grad = Vec3::ZERO;
    for (k, amp, phase) in waves {
        grad += k * (amp * (k.dot(q) + phase).cos());
    }
    grad
}

#[inline]
fn clamp_color(c: Color) -> Color {
    Color {
        r: if c.r.is_finite() {
            c.r.clamp(0.0, 1.0)
        } else {
            0.0
        },
        g: if c.g.is_finite() {
            c.g.clamp(0.0, 1.0)
        } else {
            0.0
        },
        b: if c.b.is_finite() {
            c.b.clamp(0.0, 1.0)
        } else {
            0.0
        },
        a: if c.a.is_finite() {
            c.a.clamp(0.0, 1.0)
        } else {
            0.0
        },
    }
}

#[inline]
fn lerp_color_stops(a: ColorStop, b: ColorStop, t: f32) -> Color {
    let span = b.t - a.t;
    let f = if span > 1e-6 {
        ((t - a.t) / span).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let ca = clamp_color(a.color);
    let cb = clamp_color(b.color);
    Color {
        r: ca.r + (cb.r - ca.r) * f,
        g: ca.g + (cb.g - ca.g) * f,
        b: ca.b + (cb.b - ca.b) * f,
        a: ca.a + (cb.a - ca.a) * f,
    }
}

#[inline]
fn sanitize_size(size: f32) -> f32 {
    if size.is_finite() {
        size.max(0.0)
    } else {
        0.0
    }
}

#[inline]
fn lerp_size_stops(a: SizeStop, b: SizeStop, t: f32) -> f32 {
    let span = b.t - a.t;
    let f = if span > 1e-6 {
        ((t - a.t) / span).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let sa = sanitize_size(a.size);
    let sb = sanitize_size(b.size);
    (sa + (sb - sa) * f).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_sparks_valid(sparks: &[Spark]) {
        for spark in sparks {
            assert!(spark.at.is_finite(), "spark position must be finite");
            assert!(
                spark.size.is_finite() && spark.size > 0.0,
                "spark size must be finite and positive"
            );
            assert!(spark.color.r.is_finite());
            assert!(spark.color.g.is_finite());
            assert!(spark.color.b.is_finite());
            assert!(
                spark.color.a.is_finite() && spark.color.a > 0.0,
                "emitted spark alpha must be finite and positive"
            );
            assert!(spark.glow.is_finite() && spark.glow >= 0.0);
            assert!(spark.turn.is_finite());
        }
    }

    #[test]
    fn deterministic_simulation_is_bit_exact() {
        let mut a = ParticleSystem::with_emitter(ParticleEmitter::fire(Vec3::new(1.0, 0.5, -2.0)));
        a.add_emitter(ParticleEmitter::sparks_shower(Vec3::new(0.0, 1.0, 0.0)));

        let mut b = ParticleSystem::with_emitter(ParticleEmitter::fire(Vec3::new(1.0, 0.5, -2.0)));
        b.add_emitter(ParticleEmitter::sparks_shower(Vec3::new(0.0, 1.0, 0.0)));

        for step in 0..45 {
            if step == 10 {
                a.burst(0, 12);
                b.burst(0, 12);
            }
            a.step(1.0 / 60.0);
            b.step(1.0 / 60.0);
        }

        let sparks_a = a.sparks();
        let sparks_b = b.sparks();
        assert!(!sparks_a.is_empty());
        assert_eq!(sparks_a.len(), sparks_b.len());
        for (sa, sb) in sparks_a.iter().zip(sparks_b.iter()) {
            assert_eq!(sa.at.x.to_bits(), sb.at.x.to_bits());
            assert_eq!(sa.at.y.to_bits(), sb.at.y.to_bits());
            assert_eq!(sa.at.z.to_bits(), sb.at.z.to_bits());
            assert_eq!(sa.size.to_bits(), sb.size.to_bits());
            assert_eq!(sa.color.r.to_bits(), sb.color.r.to_bits());
            assert_eq!(sa.color.g.to_bits(), sb.color.g.to_bits());
            assert_eq!(sa.color.b.to_bits(), sb.color.b.to_bits());
            assert_eq!(sa.color.a.to_bits(), sb.color.a.to_bits());
            assert_eq!(sa.glow.to_bits(), sb.glow.to_bits());
            assert_eq!(sa.speck, sb.speck);
            assert_eq!(sa.turn.to_bits(), sb.turn.to_bits());
        }

        // Resetting and re-running must reproduce the exact same output.
        a.reset();
        assert_eq!(a.active_count(), 0);
        assert_eq!(a.time(), 0.0);
        for step in 0..45 {
            if step == 10 {
                a.burst(0, 12);
            }
            a.step(1.0 / 60.0);
        }
        assert_eq!(a.sparks(), sparks_b);
    }

    #[test]
    fn rate_burst_and_max_particles_capacity_clamp() {
        let emitter = ParticleEmitter {
            rate: 10.0,
            bursts: vec![ParticleBurst {
                time: 0.25,
                count: 15,
            }],
            max_particles: 20,
            lifetime: [5.0, 5.0],
            ..ParticleEmitter::default()
        };
        let mut sys = ParticleSystem::with_emitter(emitter);

        // 0.2s at 10/s -> 2 particles, burst at 0.25s not yet crossed.
        sys.step(0.2);
        assert_eq!(sys.active_count(), 2);

        // Step across 0.25s: +1 continuous + 15 burst = 18 particles total.
        sys.step(0.1);
        assert_eq!(sys.active_count(), 18);

        // Further stepping + manual burst clamps strictly at max_particles = 20.
        sys.step(0.5);
        sys.burst(0, 50);
        assert_eq!(sys.active_count(), 20);
    }

    #[test]
    fn lifetime_expiration_retires_all_particles() {
        let emitter = ParticleEmitter {
            rate: 30.0,
            max_particles: 100,
            lifetime: [0.3, 0.5],
            ..ParticleEmitter::default()
        };
        let mut sys = ParticleSystem::with_emitter(emitter);

        for _ in 0..10 {
            sys.step(0.05);
        }
        assert!(sys.active_count() > 0);
        assert!(!sys.sparks().is_empty());

        sys.emitter_mut(0).unwrap().enabled = false;

        // Advance well past lifetime[1] (0.5s).
        for _ in 0..12 {
            sys.step(0.05);
        }
        assert_eq!(sys.active_count(), 0);
        assert!(sys.sparks().is_empty());
    }

    #[test]
    fn floor_bounce_reflects_velocity_and_never_sinks_below_floor() {
        let emitter = ParticleEmitter {
            origin: Vec3::new(0.0, 1.0, 0.0),
            direction: Vec3::NEG_Y,
            shape: EmitterShape::Point,
            rate: 0.0,
            max_particles: 4,
            lifetime: [3.0, 3.0],
            speed: [5.0, 5.0],
            gravity: Vec3::new(0.0, -9.81, 0.0),
            drag: 0.0,
            turbulence: 0.0,
            floor_y: Some(0.0),
            restitution: 0.7,
            floor_friction: 0.2,
            ..ParticleEmitter::default()
        };
        let mut sys = ParticleSystem::with_emitter(emitter);
        sys.burst(0, 1);

        let mut bounced_upward = false;
        for _ in 0..90 {
            sys.step(1.0 / 60.0);
            let p = sys.particles(0).unwrap()[0];
            assert!(
                p.position.y >= 0.0,
                "particle sank below floor: y = {}",
                p.position.y
            );
            if p.velocity.y > 0.0 {
                bounced_upward = true;
            }
        }
        assert!(
            bounced_upward,
            "particle should rebound with positive vertical velocity"
        );
    }

    #[test]
    fn curl_turbulence_deflects_particles_off_ballistic_path() {
        let base = ParticleEmitter {
            origin: Vec3::new(0.2, 0.3, -0.4),
            direction: Vec3::Y,
            shape: EmitterShape::Point,
            rate: 0.0,
            max_particles: 8,
            lifetime: [4.0, 4.0],
            speed: [2.0, 2.0],
            gravity: Vec3::new(0.0, -1.0, 0.0),
            drag: 0.0,
            turbulence: 0.0,
            turbulence_freq: 1.5,
            seed: 42,
            ..ParticleEmitter::default()
        };

        let mut ballistic = ParticleSystem::with_emitter(base.clone());
        let mut turbulent_cfg = base;
        turbulent_cfg.turbulence = 3.5;
        let mut turbulent = ParticleSystem::with_emitter(turbulent_cfg);

        ballistic.burst(0, 1);
        turbulent.burst(0, 1);

        for _ in 0..40 {
            ballistic.step(1.0 / 60.0);
            turbulent.step(1.0 / 60.0);
        }

        let p_ballistic = ballistic.particles(0).unwrap()[0];
        let p_turbulent = turbulent.particles(0).unwrap()[0];
        let lateral_diff = Vec3::new(
            p_turbulent.position.x - p_ballistic.position.x,
            0.0,
            p_turbulent.position.z - p_ballistic.position.z,
        )
        .length();
        assert!(
            lateral_diff > 0.05,
            "expected curl turbulence to deflect off ballistic path, lateral_diff = {lateral_diff}"
        );
        assert!(p_turbulent.position.is_finite());
    }

    #[test]
    fn color_gradient_and_size_curve_interpolation_and_clamping() {
        // Deliberately supply unsorted stops to verify sorting in `new`.
        let grad = ColorGradient::new(vec![
            ColorStop {
                t: 1.0,
                color: Color::rgba(0.0, 0.4, 1.0, 0.0),
            },
            ColorStop {
                t: 0.0,
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
            },
        ]);

        let start = grad.sample(-0.5);
        assert_eq!(start, Color::rgba(1.0, 0.0, 0.0, 1.0));

        let mid = grad.sample(0.5);
        assert!((mid.r - 0.5).abs() < 1e-5);
        assert!((mid.g - 0.2).abs() < 1e-5);
        assert!((mid.b - 0.5).abs() < 1e-5);
        assert!((mid.a - 0.5).abs() < 1e-5);

        let end = grad.sample(1.5);
        assert_eq!(end, Color::rgba(0.0, 0.4, 1.0, 0.0));

        let curve = SizeCurve::new(vec![
            SizeStop { t: 0.8, size: 0.5 },
            SizeStop { t: 0.2, size: 0.1 },
        ]);
        assert!((curve.sample(-1.0) - 0.1).abs() < 1e-5);
        assert!((curve.sample(0.2) - 0.1).abs() < 1e-5);
        assert!((curve.sample(0.5) - 0.3).abs() < 1e-5);
        assert!((curve.sample(0.8) - 0.5).abs() < 1e-5);
        assert!((curve.sample(2.0) - 0.5).abs() < 1e-5);
    }

    #[test]
    fn all_five_vfx_presets_step_and_emit_valid_sparks() {
        let presets = [
            ("fire", ParticleEmitter::fire(Vec3::new(0.0, 0.2, 0.0))),
            ("smoke", ParticleEmitter::smoke(Vec3::new(0.0, 0.5, 0.0))),
            (
                "sparks_shower",
                ParticleEmitter::sparks_shower(Vec3::new(0.0, 1.2, 0.0)),
            ),
            (
                "magic_vortex",
                ParticleEmitter::magic_vortex(Vec3::new(0.0, 0.1, 0.0)),
            ),
            ("snow", ParticleEmitter::snow(Vec3::new(0.0, 4.0, 0.0), 3.0)),
        ];

        for (name, preset) in presets {
            let mut sys = ParticleSystem::with_emitter(preset);
            for _ in 0..30 {
                sys.step(1.0 / 30.0);
            }
            assert!(
                sys.active_count() > 0,
                "preset `{name}` should have active particles"
            );
            let mut sparks = Vec::new();
            sys.emit_sparks(&mut sparks);
            assert!(
                !sparks.is_empty(),
                "preset `{name}` should emit visible sparks"
            );
            assert_sparks_valid(&sparks);
        }
    }

    #[test]
    fn late_added_emitter_fires_time_zero_and_relative_bursts() {
        // Regression test for 252-10: an emitter added after the ParticleSystem has already run
        // for 5 seconds must still fire its t = 0.0 opening burst and later relative bursts.
        let mut sys = ParticleSystem::new();
        for _ in 0..300 {
            sys.step(1.0 / 60.0);
        }
        assert!(sys.time() >= 4.9);

        let mut impact = ParticleEmitter::sparks_shower(Vec3::ZERO);
        impact.rate = 0.0; // Isolate bursts from continuous rate.
        impact.bursts = vec![
            ParticleBurst {
                time: 0.0,
                count: 24,
            },
            ParticleBurst {
                time: 0.2,
                count: 10,
            },
        ];
        let idx = sys.add_emitter(impact);

        sys.step(1.0 / 60.0);
        let first_count = sys.particles(idx).unwrap().len();
        assert_eq!(
            first_count, 24,
            "late-added emitter must fire its t=0.0 burst on its first step"
        );

        // Advance 0.25s so the t=0.2 relative burst also fires.
        for _ in 0..15 {
            sys.step(1.0 / 60.0);
        }
        let after_second = sys.particles(idx).unwrap().len();
        assert!(
            after_second >= 30,
            "late-added emitter must fire relative bursts too: got {after_second}"
        );
    }
}
