//! Paint decorations for any laid-out entity: per-corner radii, gradients,
//! box shadows, and per-side or dashed borders.
//!
//! These are read by a paint projection. They do not change layout, hit
//! testing, or the entity's [`crate::Clip`].

use crate::style::Color;
use crate::world::Component;

impl Component for Corners {}
impl Component for Gradient {}
impl Component for Shadows {}
impl Component for BorderSides {}
impl Component for BorderGradient {}
impl Component for ClipRounded {}
impl Component for CornerSmoothing {}
impl Component for ArcStroke {}

/// Corner radii in logical points: top-left, top-right, bottom-right,
/// bottom-left. Overrides [`crate::Radius`]. Each radius is clamped to half
/// the shorter side when painted.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Corners(
    /// Top-left, top-right, bottom-right, bottom-left.
    pub [f32; 4],
);

impl Corners {
    /// All four corners at `radius`.
    pub const fn all(radius: f32) -> Self {
        Self([radius; 4])
    }

    /// Top corners at `top`, bottom corners at `bottom`.
    pub const fn top_bottom(top: f32, bottom: f32) -> Self {
        Self([top, top, bottom, bottom])
    }
}

/// Continuous ("squircle") corners for [`crate::Radius`] and [`Corners`].
///
/// `0.0` keeps circular arcs. Larger values blend the edge into the corner
/// over a longer run and tighten the curve at the diagonal, like the corners
/// of Apple's continuous rounded rectangles; [`Self::CONTINUOUS`] is that look.
/// Values are clamped to `0..=1`.
///
/// Each corner becomes a superellipse `|x|^n + |y|^n = R^n` with
/// `R = min(r * (1 + s / 2), h)` and `n = 2 + 2.6 * s * k`, where `r` is the
/// corner radius, `h` half the shorter side, and `k` fades from 1 to 0 as `r`
/// approaches `h`, so capsules keep round ends.
///
/// Applies to fills, gradients, borders, box shadows, a [`ClipRounded`] on the
/// same entity, and [`crate::Material`] glass. Images, canvas drawings,
/// [`crate::BackdropBlur`] and group layers keep circular corners. Layout and
/// hit testing are unchanged.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CornerSmoothing(
    /// `0.0..=1.0`.
    pub f32,
);

impl CornerSmoothing {
    /// The continuous corner most platform design kits use (60%).
    pub const CONTINUOUS: Self = Self(0.6);

    /// The bounded amount: finite and in `0..=1`, otherwise `0.0`.
    pub fn amount(self) -> f32 {
        if self.0.is_finite() {
            self.0.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

/// A stroked circular arc centred in the entity's box, with round caps, such
/// as a progress ring or spinner. Paint-only: layout and hit testing are
/// unchanged. The circle fits the shorter side, inset by half the width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArcStroke {
    /// Where the arc starts, in turns clockwise from 12 o'clock.
    pub start: f32,
    /// How far it runs clockwise, in turns. `1.0` or more is a full circle;
    /// zero or less paints nothing.
    pub sweep: f32,
    /// Stroke width in logical points.
    pub width: f32,
    /// Straight-alpha sRGB stroke color.
    pub color: Color,
}

impl ArcStroke {
    /// A full circle: the track under a progress arc.
    pub const fn ring(width: f32, color: Color) -> Self {
        Self {
            start: 0.0,
            sweep: 1.0,
            width,
            color,
        }
    }
}

/// One color stop. `offset` is the position along the gradient in `0..=1`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradientStop {
    /// Position along the gradient, `0.0..=1.0`. Stops are sorted when painted.
    pub offset: f32,
    /// Straight-alpha sRGB color.
    pub color: Color,
}

impl GradientStop {
    /// Stop at `offset` with `color`.
    pub const fn new(offset: f32, color: Color) -> Self {
        Self { offset, color }
    }
}

/// Gradient painted over the entity's [`Color`] fill, clipped to its corners.
///
/// Colors interpolate in the surface's working space, the same space used for
/// blending: linear light on an sRGB target.
#[derive(Clone, Debug, PartialEq)]
pub enum Gradient {
    /// Along a line through the center. `angle` is in radians clockwise from
    /// pointing down (`0.0` runs top to bottom, like CSS `180deg`); the line
    /// spans the box so the first and last stops reach its corners.
    Linear {
        /// Radians, clockwise, `0.0` = top to bottom.
        angle: f32,
        /// At least one stop.
        stops: Vec<GradientStop>,
    },
    /// Circles around `center`.
    Radial {
        /// Center as a fraction of the box, `[0.5, 0.5]` is the middle.
        center: [f32; 2],
        /// Radius of the last stop as a fraction of half the shorter side.
        radius: f32,
        /// At least one stop.
        stops: Vec<GradientStop>,
    },
    /// Sweeps once around `center`, like CSS `conic-gradient`. Offset 0 starts
    /// at `angle` and runs clockwise to 1 back at the start; repeat the first
    /// colour as the last stop for a seamless loop.
    Conic {
        /// Center as a fraction of the box, `[0.5, 0.5]` is the middle.
        center: [f32; 2],
        /// Radians, clockwise, `0.0` = pointing up (12 o'clock).
        angle: f32,
        /// At least one stop.
        stops: Vec<GradientStop>,
    },
}

impl Gradient {
    /// Two-stop gradient from `top` to `bottom`.
    pub fn vertical(top: Color, bottom: Color) -> Self {
        Self::Linear {
            angle: 0.0,
            stops: vec![GradientStop::new(0.0, top), GradientStop::new(1.0, bottom)],
        }
    }

    /// Two-stop gradient from `left` to `right`.
    pub fn horizontal(left: Color, right: Color) -> Self {
        Self::Linear {
            angle: -std::f32::consts::FRAC_PI_2,
            stops: vec![GradientStop::new(0.0, left), GradientStop::new(1.0, right)],
        }
    }

    /// A seamless sweep around the middle through `colors`, evenly spaced,
    /// closing back on the first. Empty `colors` paints nothing.
    pub fn sweep(colors: impl IntoIterator<Item = Color>) -> Self {
        let colors: Vec<Color> = colors.into_iter().collect();
        let n = colors.len();
        let mut stops: Vec<GradientStop> = colors
            .iter()
            .enumerate()
            .map(|(i, c)| GradientStop::new(i as f32 / n.max(1) as f32, *c))
            .collect();
        if let Some(first) = colors.first() {
            stops.push(GradientStop::new(1.0, *first));
        }
        Self::Conic {
            center: [0.5, 0.5],
            angle: 0.0,
            stops,
        }
    }

    /// The stops, in the order given.
    pub fn stops(&self) -> &[GradientStop] {
        match self {
            Self::Linear { stops, .. } | Self::Radial { stops, .. } | Self::Conic { stops, .. } => {
                stops
            }
        }
    }

    /// Mutable stops, in the order given.
    pub fn stops_mut(&mut self) -> &mut Vec<GradientStop> {
        match self {
            Self::Linear { stops, .. } | Self::Radial { stops, .. } | Self::Conic { stops, .. } => {
                stops
            }
        }
    }
}

/// One box shadow, CSS style.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    /// Offset in logical points, x then y (down).
    pub offset: [f32; 2],
    /// Blur radius in logical points (`2σ`, as CSS `box-shadow`).
    pub blur: f32,
    /// Grows (or with a negative value shrinks) the shadow shape.
    pub spread: f32,
    /// Straight-alpha sRGB color; alpha is the shadow opacity.
    pub color: Color,
    /// Drawn inside the box instead of behind it.
    pub inset: bool,
}

impl Shadow {
    /// Outer shadow `y` points down with `blur` and `color`.
    pub const fn drop(y: f32, blur: f32, color: Color) -> Self {
        Self {
            offset: [0.0, y],
            blur,
            spread: 0.0,
            color,
            inset: false,
        }
    }
}

/// Box shadows in paint order. Outer shadows draw behind the fill; inset
/// shadows draw over the fill and gradient, under the border and children.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shadows(
    /// First entry is painted first.
    pub Vec<Shadow>,
);

/// Inset border with a width per side and an optional dash pattern.
/// Overrides [`crate::Border`]. Follows [`Corners`] or [`crate::Radius`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BorderSides {
    /// Straight-alpha sRGB color.
    pub color: Color,
    /// Logical points: top, right, bottom, left.
    pub widths: [f32; 4],
    /// Dash and gap length in logical points. `None` is solid.
    pub dash: Option<[f32; 2]>,
}

impl BorderSides {
    /// Same width on every side.
    pub const fn uniform(color: Color, width: f32) -> Self {
        Self {
            color,
            widths: [width; 4],
            dash: None,
        }
    }

    /// Same border, dashed.
    pub const fn dashed(mut self, dash: f32, gap: f32) -> Self {
        self.dash = Some([dash, gap]);
        self
    }
}

/// Paints the entity's border with a gradient instead of a solid colour.
///
/// The ring is the entity's [`BorderSides`] (widths, dash and colour ignored
/// in favour of the gradient's stops) or, without one, its [`crate::Border`]
/// width. It follows [`Corners`] or [`crate::Radius`] and
/// [`CornerSmoothing`]. The gradient spans the entity's box, so a linear
/// gradient runs corner to corner and a [`Gradient::Conic`] sweeps around the
/// middle. Without a border nothing is painted.
///
/// [`Self::spinning`] turns the gradient a full revolution every `period`
/// seconds (a rotating highlight). Under reduced motion it holds still.
/// Layout, hit testing and accessibility are unchanged.
#[derive(Clone, Debug, PartialEq)]
pub struct BorderGradient {
    /// Gradient over the entity's box, painted only inside the ring.
    pub gradient: Gradient,
    /// Seconds per clockwise revolution. `0.0` (or not finite) holds still.
    pub period: f32,
}

impl BorderGradient {
    /// A still gradient border.
    pub fn new(gradient: Gradient) -> Self {
        Self {
            gradient,
            period: 0.0,
        }
    }

    /// The same border turning once every `period` seconds.
    pub fn spinning(mut self, period: f32) -> Self {
        self.period = period;
        self
    }

    /// The border spins: a positive, finite period.
    pub fn spins(&self) -> bool {
        self.period.is_finite() && self.period > 0.0
    }

    /// Clockwise rotation in radians at `seconds` of app time; zero when still.
    pub fn rotation(&self, seconds: f64) -> f32 {
        if !self.spins() {
            return 0.0;
        }
        let turns = (seconds / f64::from(self.period)).fract();
        (turns * std::f64::consts::TAU) as f32
    }
}

/// Some shown node has a spinning [`BorderGradient`] and motion is not reduced.
pub(crate) fn animating(world: &crate::world::World) -> bool {
    if crate::motion::reduced_motion(world) {
        return false;
    }
    world
        .entities_with::<BorderGradient>()
        .into_iter()
        .any(|e| {
            world.get::<BorderGradient>(e).is_some_and(|b| b.spins())
                && world.get::<crate::Rect>(e).is_some()
                && crate::slot::shown(world, e)
        })
}

/// Masks the entity and its descendants to its rounded rectangle, with an
/// optional soft edge.
///
/// The mask applies to fills, decorations and text. Images and canvas
/// drawings keep the rectangular [`crate::Clip`]. A nested `ClipRounded`
/// replaces the outer one for its own subtree. Hit testing stays rectangular.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ClipRounded {
    /// Top-left, top-right, bottom-right, bottom-left radii in logical points.
    pub corners: [f32; 4],
    /// Width of the soft edge in logical points, measured inward from the
    /// rectangle. `0.0` is a hard, anti-aliased edge.
    pub feather: f32,
}

impl ClipRounded {
    /// Same radius on every corner, hard edge.
    pub const fn radius(radius: f32) -> Self {
        Self {
            corners: [radius; 4],
            feather: 0.0,
        }
    }

    /// Same mask with a soft edge `feather` points wide.
    pub const fn feathered(mut self, feather: f32) -> Self {
        self.feather = feather;
        self
    }
}
