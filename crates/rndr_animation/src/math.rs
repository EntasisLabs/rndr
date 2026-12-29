//! Deterministic 2D math primitives shared across `rndr_animation` modules.

use rndr_core::Color;
use rndr_paint::Affine;
use serde::{Deserialize, Serialize};
use std::ops::{Add, AddAssign, Mul, Neg, Sub, SubAssign};

/// A 2D vector or point in stage-space logical units (x right, y down).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Vec2 {
    /// Horizontal component.
    pub x: f32,
    /// Vertical component.
    pub y: f32,
}

impl Vec2 {
    /// The zero vector `(0, 0)`.
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };

    /// The unit vector `(1, 1)`.
    pub const ONE: Self = Self { x: 1.0, y: 1.0 };

    /// Construct a vector from `(x, y)`.
    #[inline]
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    /// Construct a vector with both components set to `v`.
    #[inline]
    pub const fn splat(v: f32) -> Self {
        Self { x: v, y: v }
    }

    /// Convert to a two-element `[x, y]` array for `rndr_paint` APIs.
    #[inline]
    pub const fn to_array(self) -> [f32; 2] {
        [self.x, self.y]
    }

    /// Construct from a two-element `[x, y]` array.
    #[inline]
    pub const fn from_array(a: [f32; 2]) -> Self {
        Self { x: a[0], y: a[1] }
    }

    /// Squared Euclidean length.
    #[inline]
    pub fn length_squared(self) -> f32 {
        self.x * self.x + self.y * self.y
    }

    /// Euclidean length.
    #[inline]
    pub fn length(self) -> f32 {
        self.length_squared().sqrt()
    }

    /// Unit-length vector in the same direction, or [`Vec2::ZERO`] if degenerate.
    #[inline]
    pub fn normalize_or_zero(self) -> Self {
        let len = self.length();
        if len.is_finite() && len > 1.0e-6 {
            Self::new(self.x / len, self.y / len)
        } else {
            Self::ZERO
        }
    }

    /// Vector perpendicular to `self` rotated +90 degrees clockwise in y-down space.
    #[inline]
    pub const fn perp(self) -> Self {
        Self::new(-self.y, self.x)
    }

    /// Dot product of `self` and `other`.
    #[inline]
    pub fn dot(self, other: Self) -> f32 {
        self.x * other.x + self.y * other.y
    }

    /// Rotate `self` by `radians` clockwise in y-down space.
    #[inline]
    pub fn rotate(self, radians: f32) -> Self {
        let (s, c) = radians.sin_cos();
        Self::new(self.x * c - self.y * s, self.x * s + self.y * c)
    }

    /// Linearly interpolate from `self` toward `other` by `t`.
    #[inline]
    pub fn lerp(self, other: Self, t: f32) -> Self {
        Self::new(lerp(self.x, other.x, t), lerp(self.y, other.y, t))
    }

    /// Component-wise multiplication.
    #[inline]
    pub fn hadamard(self, other: Self) -> Self {
        Self::new(self.x * other.x, self.y * other.y)
    }

    /// Unit vector pointing along `radians` (0 = +x, pi/2 = +y in y-down space).
    #[inline]
    pub fn from_angle(radians: f32) -> Self {
        let (s, c) = radians.sin_cos();
        Self::new(c, s)
    }
}

impl From<[f32; 2]> for Vec2 {
    #[inline]
    fn from(value: [f32; 2]) -> Self {
        Self::from_array(value)
    }
}

impl From<Vec2> for [f32; 2] {
    #[inline]
    fn from(value: Vec2) -> Self {
        value.to_array()
    }
}

impl Add for Vec2 {
    type Output = Self;
    #[inline]
    fn add(self, rhs: Self) -> Self {
        Self::new(self.x + rhs.x, self.y + rhs.y)
    }
}

impl AddAssign for Vec2 {
    #[inline]
    fn add_assign(&mut self, rhs: Self) {
        self.x += rhs.x;
        self.y += rhs.y;
    }
}

impl Sub for Vec2 {
    type Output = Self;
    #[inline]
    fn sub(self, rhs: Self) -> Self {
        Self::new(self.x - rhs.x, self.y - rhs.y)
    }
}

impl SubAssign for Vec2 {
    #[inline]
    fn sub_assign(&mut self, rhs: Self) {
        self.x -= rhs.x;
        self.y -= rhs.y;
    }
}

impl Mul<f32> for Vec2 {
    type Output = Self;
    #[inline]
    fn mul(self, rhs: f32) -> Self {
        Self::new(self.x * rhs, self.y * rhs)
    }
}

impl Mul<Vec2> for f32 {
    type Output = Vec2;
    #[inline]
    fn mul(self, rhs: Vec2) -> Vec2 {
        Vec2::new(self * rhs.x, self * rhs.y)
    }
}

impl Neg for Vec2 {
    type Output = Self;
    #[inline]
    fn neg(self) -> Self {
        Self::new(-self.x, -self.y)
    }
}

/// 2D TRS transform with an explicit local pivot (anchor) point.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transform2d {
    /// Translation in parent space.
    pub position: Vec2,
    /// Clockwise rotation in radians (y-down space).
    pub rotation: f32,
    /// Non-uniform scale factor around [`Self::pivot`].
    pub scale: Vec2,
    /// Local anchor point that rotation and scale act around.
    pub pivot: Vec2,
}

impl Default for Transform2d {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform2d {
    /// Identity transform.
    pub const IDENTITY: Self = Self {
        position: Vec2::ZERO,
        rotation: 0.0,
        scale: Vec2::ONE,
        pivot: Vec2::ZERO,
    };

    /// Pure translation transform.
    pub const fn from_position(position: Vec2) -> Self {
        Self {
            position,
            ..Self::IDENTITY
        }
    }

    /// Builder helper setting [`Self::rotation`] in radians.
    pub const fn with_rotation(mut self, rotation: f32) -> Self {
        self.rotation = rotation;
        self
    }

    /// Builder helper setting uniform [`Self::scale`].
    pub const fn with_uniform_scale(mut self, s: f32) -> Self {
        self.scale = Vec2::splat(s);
        self
    }

    /// Builder helper setting non-uniform [`Self::scale`].
    pub const fn with_scale(mut self, scale: Vec2) -> Self {
        self.scale = scale;
        self
    }

    /// Builder helper setting [`Self::pivot`].
    pub const fn with_pivot(mut self, pivot: Vec2) -> Self {
        self.pivot = pivot;
        self
    }

    /// Convert to a [`rndr_paint::Affine`] applying `-pivot -> scale -> rotate -> +position`.
    pub fn to_affine(self) -> Affine {
        Affine::translate(-self.pivot.x, -self.pivot.y)
            .then(Affine::scale_xy(self.scale.x, self.scale.y))
            .then(Affine::rotate(self.rotation))
            .then(Affine::translate(self.position.x, self.position.y))
    }

    /// Interpolate component-wise between two transforms.
    pub fn lerp(self, other: Self, t: f32) -> Self {
        Self {
            position: self.position.lerp(other.position, t),
            rotation: lerp(self.rotation, other.rotation, t),
            scale: self.scale.lerp(other.scale, t),
            pivot: self.pivot.lerp(other.pivot, t),
        }
    }
}

/// Linear interpolation between `a` and `b` at parameter `t`.
#[inline]
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Clamp `v` to `[0.0, 1.0]`, returning `0.0` for non-finite inputs.
#[inline]
pub fn clamp01(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Linearly interpolate two [`Color`] values component-wise (clamped to `[0, 1]`).
#[inline]
pub fn lerp_color(a: Color, b: Color, t: f32) -> Color {
    let t = clamp01(t);
    Color::rgba(
        // design-lint: Component-wise color interpolation math.
        lerp(a.r, b.r, t),
        lerp(a.g, b.g, t),
        lerp(a.b, b.b, t),
        lerp(a.a, b.a, t),
    )
}

/// Return `color` with its alpha multiplied by `alpha_scale` (clamped to `[0, 1]`).
#[inline]
pub fn scale_alpha(color: Color, alpha_scale: f32) -> Color {
    Color::rgba(
        // design-lint: Component-wise alpha scaling math.
        color.r,
        color.g,
        color.b,
        clamp01(color.a * clamp01(alpha_scale)),
    )
}

/// Deterministic splitmix64 hash returning a float in `[0.0, 1.0)`.
#[inline]
pub fn hash_unit(seed: u64, index: u64) -> f32 {
    let mut z = seed
        .wrapping_add(index.wrapping_mul(0x9E37_79B9_7F4A_7C15))
        .wrapping_add(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    // Use top 24 bits for exact IEEE-754 mantissa precision in [0, 1).
    ((z >> 40) as f32) * (1.0 / 16_777_216.0)
}

/// Deterministic signed hash in `[-1.0, 1.0)`.
#[inline]
pub fn hash_signed(seed: u64, index: u64) -> f32 {
    hash_unit(seed, index) * 2.0 - 1.0
}

/// Smooth 1D deterministic value noise in `[-1.0, 1.0]` evaluated at coordinate `x`.
pub fn smooth_noise_1d(seed: u64, x: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    let i0 = x.floor();
    let f = x - i0;
    // Quintic smoothstep for C2 continuity.
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let k0 = i0 as i64 as u64;
    let k1 = (i0 as i64).wrapping_add(1) as u64;
    lerp(hash_signed(seed, k0), hash_signed(seed, k1), u)
}
