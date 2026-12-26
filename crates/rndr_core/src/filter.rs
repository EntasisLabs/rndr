//! Composable image filters for a node's own pixels ([`Filters`]) or for
//! whatever is drawn behind it ([`BackdropFilters`]).
//!
//! A filter list runs in order, one pass per filter, so a later filter sees
//! the result of the earlier ones: duotone then halftone gives coloured dots
//! on the duotone, while halftone then duotone tints a dot screen. Sizes are
//! logical points and patterns are anchored to the node's top-left, so they
//! stay put and crisp when the node moves or the scale changes.
//!
//! Filters follow the node's rounded corners and its parent's clip. Under
//! reduced motion an animated filter (flickering scanlines) holds still.
//! Layout, hit testing and accessibility are unchanged. Film grain is
//! [`crate::fx::Grain`] and liquid glass is [`crate::Material`]; both combine
//! with filters.
use crate::world::{Component, World};
use crate::{Color, Entity};

impl Component for Filters {}
impl Component for BackdropFilters {}
impl Component for Dissolve {}
impl Component for Wipe {}

/// Longest filter list a node runs; further filters are dropped.
pub const MAX_FILTERS: usize = 8;

/// One image filter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Filter {
    /// Map brightness onto two colours: dark pixels take `shadow`, light
    /// pixels `highlight`.
    Duotone {
        /// Colour of the darkest pixels.
        shadow: Color,
        /// Colour of the lightest pixels.
        highlight: Color,
    },
    /// A dot screen: one dot per cell, sized by how dark the cell is and
    /// coloured by the image under it.
    Halftone {
        /// Cell size in logical points (2–64).
        cell: f32,
        /// Screen angle in radians; print screens use about 45°.
        angle: f32,
        /// Colour between dots. `None` leaves it clear.
        paper: Option<Color>,
    },
    /// Ordered (8×8 Bayer) dithering down to a few levels per channel.
    Dither {
        /// Levels per channel (2–16). Two is one bit.
        levels: u32,
        /// Size of one dither texel in logical points (0.5–8).
        scale: f32,
    },
    /// Blocks of one colour.
    Pixelate {
        /// Block size in logical points (1–128).
        cell: f32,
    },
    /// CRT scanlines: darkened rows with a faint glow between them.
    Scanlines {
        /// Distance between lines in logical points (1–32).
        spacing: f32,
        /// How dark the lines are, `0..=1`.
        strength: f32,
        /// Let the lines roll and flicker slowly.
        flicker: bool,
    },
    /// Red and blue split apart, outward from the node's centre.
    ChromaticAberration {
        /// Split at the edges, in logical points (0–32).
        offset: f32,
    },
    /// Toward grey, `0..=1`.
    Desaturate {
        /// How far toward grey: `1.0` is fully grey.
        amount: f32,
    },
    /// Toward one colour, keeping brightness.
    Tint {
        /// Tint colour.
        color: Color,
        /// How far toward the tint, `0..=1`.
        amount: f32,
    },
}

impl Filter {
    /// Duotone from `shadow` to `highlight`.
    pub const fn duotone(shadow: Color, highlight: Color) -> Self {
        Self::Duotone { shadow, highlight }
    }
    /// A clear-paper dot screen of `cell`-point cells at 45°.
    pub const fn halftone(cell: f32) -> Self {
        Self::Halftone {
            cell,
            angle: std::f32::consts::FRAC_PI_4,
            paper: None,
        }
    }
    /// One-bit-per-channel Bayer dither at one point per texel.
    pub const fn dither(levels: u32) -> Self {
        Self::Dither { levels, scale: 1.0 }
    }
    /// Blocks of `cell` points.
    pub const fn pixelate(cell: f32) -> Self {
        Self::Pixelate { cell }
    }
    /// Steady scanlines `spacing` points apart at 35% strength.
    pub const fn scanlines(spacing: f32) -> Self {
        Self::Scanlines {
            spacing,
            strength: 0.35,
            flicker: false,
        }
    }
    /// A red/blue split of `offset` points at the edges.
    pub const fn chromatic_aberration(offset: f32) -> Self {
        Self::ChromaticAberration { offset }
    }
    /// Fully grey.
    pub const fn grayscale() -> Self {
        Self::Desaturate { amount: 1.0 }
    }
    /// Halfway toward `color`.
    pub const fn tint(color: Color) -> Self {
        Self::Tint { color, amount: 0.5 }
    }

    /// Animates on its own (and so keeps frames coming) unless held still.
    pub fn moves(&self) -> bool {
        matches!(self, Self::Scanlines { flicker: true, .. })
    }

    /// Shader mode and wire data. `still` holds animation (reduced motion).
    ///
    /// Data, by mode: duotone `[shadow rgb…, highlight rgb…]`; halftone
    /// `[cell, angle, paper rgb…, paper alpha]`; dither `[levels, scale]`;
    /// pixelate `[cell]`; scanlines `[spacing, strength, flicker]`;
    /// chromatic `[offset]`; desaturate `[amount]`; tint `[rgb…, amount]`.
    /// Colours are sRGB channels; lengths are logical points.
    pub fn wire(&self, still: bool) -> (u32, [f32; 8]) {
        let unit = |v: f32| bounded(v, 0.0, 1.0);
        let rgb = |c: Color| [unit(c.r), unit(c.g), unit(c.b)];
        match *self {
            Self::Duotone { shadow, highlight } => {
                let [a, b, c] = rgb(shadow);
                let [d, e, f] = rgb(highlight);
                (0, [a, b, c, d, e, f, 0.0, 0.0])
            }
            Self::Halftone { cell, angle, paper } => {
                let (p, alpha) = paper.map_or(([0.0; 3], 0.0), |c| (rgb(c), unit(c.a)));
                let angle = if angle.is_finite() { angle } else { 0.0 };
                (
                    1,
                    [
                        bounded(cell, 2.0, 64.0),
                        angle,
                        p[0],
                        p[1],
                        p[2],
                        alpha,
                        0.0,
                        0.0,
                    ],
                )
            }
            Self::Dither { levels, scale } => (
                2,
                [
                    levels.clamp(2, 16) as f32,
                    bounded(scale, 0.5, 8.0),
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                ],
            ),
            Self::Pixelate { cell } => (
                3,
                [bounded(cell, 1.0, 128.0), 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            ),
            Self::Scanlines {
                spacing,
                strength,
                flicker,
            } => (
                4,
                [
                    bounded(spacing, 1.0, 32.0),
                    unit(strength),
                    if flicker && !still { 1.0 } else { 0.0 },
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                ],
            ),
            Self::ChromaticAberration { offset } => (
                5,
                [
                    bounded(offset, 0.0, 32.0),
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                ],
            ),
            Self::Desaturate { amount } => (6, [unit(amount), 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
            Self::Tint { color, amount } => {
                let [r, g, b] = rgb(color);
                (7, [r, g, b, unit(amount), 0.0, 0.0, 0.0, 0.0])
            }
        }
    }
}

fn bounded(v: f32, low: f32, high: f32) -> f32 {
    if v.is_finite() {
        v.clamp(low, high)
    } else {
        low
    }
}

/// Filters on the node and its children, run in order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filters(pub Vec<Filter>);
impl Filters {
    /// The first [`MAX_FILTERS`] of `filters`, in order.
    pub fn new(filters: impl IntoIterator<Item = Filter>) -> Self {
        Self(filters.into_iter().take(MAX_FILTERS).collect())
    }
}

/// Filters on whatever is drawn behind the node, inside its corners, run in
/// order. Like a backdrop blur, it reads what the app has drawn so far.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BackdropFilters(pub Vec<Filter>);
impl BackdropFilters {
    /// The first [`MAX_FILTERS`] of `filters`, in order.
    pub fn new(filters: impl IntoIterator<Item = Filter>) -> Self {
        Self(filters.into_iter().take(MAX_FILTERS).collect())
    }
}

/// The node and its children break up in a fine noise pattern: `0.0` whole,
/// `1.0` gone, with a soft lit edge where pixels are leaving. Usually driven by
/// [`crate::motion::Prop::Dissolve`] or a [`crate::motion::Transition`];
/// runs after the node's [`Filters`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Dissolve(pub f32);

/// Shape a [`Wipe`] sweeps across a node.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WipePattern {
    /// One straight edge crossing the node at `angle` radians: `0.0`
    /// travels left to right, `FRAC_PI_2` top to bottom.
    Linear {
        /// Direction of travel, clockwise from rightward.
        angle: f32,
    },
    /// `count` parallel slats that close together, like venetian blinds.
    Blinds {
        /// Number of slats, at least 1.
        count: u32,
        /// Slat direction, as for [`WipePattern::Linear`].
        angle: f32,
    },
    /// Two doors that close from the outer edges toward the middle line
    /// through the node, `vertical` for a left and right pair.
    Barn {
        /// The doors meet on a vertical line.
        vertical: bool,
    },
    /// A circle closing on the node's center.
    Iris,
    /// A hand sweeping clockwise from 12 o'clock.
    Clock,
    /// `cells` by `cells` squares, each closing on its own center, in a
    /// staggered order.
    Checker {
        /// Squares per side, at least 1.
        cells: u32,
    },
}

impl Default for WipePattern {
    fn default() -> Self {
        Self::Linear { angle: 0.0 }
    }
}

/// The node and its children are cut away along a [`WipePattern`]:
/// [`Self::amount`] `0.0` whole, `1.0` gone. Usually driven by
/// [`crate::motion::Prop::Wipe`] or a [`crate::motion::Transition`]; runs
/// after the node's [`Filters`], with [`Dissolve`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wipe {
    /// Shape of the cut.
    pub pattern: WipePattern,
    /// Share cut away, `0.0..=1.0`.
    pub amount: f32,
    /// Width of the soft edge in logical points. `0.0` is a hard edge.
    pub softness: f32,
}

impl Wipe {
    /// `pattern` at `amount`, with a 1-point soft edge.
    pub fn new(pattern: WipePattern, amount: f32) -> Self {
        Self {
            pattern,
            amount,
            softness: 1.0,
        }
    }
}

/// Wire data for a dissolve pass: mode 8, `[amount, grain points]`.
pub fn dissolve_wire(amount: f32) -> (u32, [f32; 8]) {
    (
        8,
        [bounded(amount, 0.0, 1.0), 3.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    )
}

/// Wire data for a wipe pass: mode 9, `[pattern, amount, softness, p0, p1]`.
///
/// Patterns: `0` [`WipePattern::Linear`] (`p0` angle), `1`
/// [`WipePattern::Blinds`] (`p0` count, `p1` angle), `2`
/// [`WipePattern::Barn`] (`p0` `1.0` when vertical), `3`
/// [`WipePattern::Iris`], `4` [`WipePattern::Clock`] and `5`
/// [`WipePattern::Checker`] (`p0` cells). `amount` is clamped to
/// `0.0..=1.0`, softness to `0.0..=256.0` points, counts to `1..=256` and
/// non-finite values fall back to their lowest.
pub fn wipe_wire(wipe: &Wipe) -> (u32, [f32; 8]) {
    let angle = |a: f32| if a.is_finite() { a } else { 0.0 };
    let (pattern, p0, p1) = match wipe.pattern {
        WipePattern::Linear { angle: a } => (0.0, angle(a), 0.0),
        WipePattern::Blinds { count, angle: a } => (1.0, count.clamp(1, 256) as f32, angle(a)),
        WipePattern::Barn { vertical } => (2.0, if vertical { 1.0 } else { 0.0 }, 0.0),
        WipePattern::Iris => (3.0, 0.0, 0.0),
        WipePattern::Clock => (4.0, 0.0, 0.0),
        WipePattern::Checker { cells } => (5.0, cells.clamp(1, 256) as f32, 0.0),
    };
    (
        9,
        [
            pattern,
            bounded(wipe.amount, 0.0, 1.0),
            bounded(wipe.softness, 0.0, 256.0),
            p0,
            p1,
            0.0,
            0.0,
            0.0,
        ],
    )
}

/// Some shown node has a filter that animates on its own.
pub(crate) fn animating(world: &World) -> bool {
    if crate::motion::reduced_motion(world) {
        return false;
    }
    let moves = |list: &[Filter]| list.iter().take(MAX_FILTERS).any(Filter::moves);
    let shown = |e: Entity| world.get::<crate::Rect>(e).is_some() && crate::slot::shown(world, e);
    world
        .entities_with::<Filters>()
        .into_iter()
        .any(|e| world.get::<Filters>(e).is_some_and(|f| moves(&f.0)) && shown(e))
        || world
            .entities_with::<BackdropFilters>()
            .into_iter()
            .any(|e| world.get::<BackdropFilters>(e).is_some_and(|f| moves(&f.0)) && shown(e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_data_clamps_and_still_holds_flicker() {
        let (mode, d) = Filter::halftone(200.0).wire(false);
        assert_eq!((mode, d[0]), (1, 64.0));
        let crt = Filter::Scanlines {
            spacing: 3.0,
            strength: 2.0,
            flicker: true,
        };
        assert!(crt.moves());
        assert_eq!(crt.wire(false).1[..3], [3.0, 1.0, 1.0]);
        assert_eq!(crt.wire(true).1[2], 0.0, "reduced motion");
        assert_eq!(Filter::dither(99).wire(false).1[0], 16.0);
        assert_eq!(Filter::pixelate(f32::NAN).wire(false).1[0], 1.0);
        let duo = Filter::duotone(Color::rgb(0.0, 0.0, 1.0), Color::rgb(1.0, 1.0, 0.0));
        assert_eq!(
            duo.wire(false),
            (0, [0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0])
        );
    }

    #[test]
    fn lists_keep_order_and_cap_their_length() {
        let list = Filters::new((0..20).map(|i| Filter::pixelate(i as f32 + 1.0)));
        assert_eq!(list.0.len(), MAX_FILTERS);
        assert_eq!(list.0[0], Filter::pixelate(1.0));
    }

    #[test]
    fn wipe_wire_encodes_pattern_amount_softness_and_parameters() {
        let blinds = Wipe {
            pattern: WipePattern::Blinds {
                count: 0,
                angle: 1.5,
            },
            amount: 2.0,
            softness: 4.0,
        };
        assert_eq!(
            wipe_wire(&blinds),
            (9, [1.0, 1.0, 4.0, 1.0, 1.5, 0.0, 0.0, 0.0])
        );
        let barn = Wipe::new(WipePattern::Barn { vertical: true }, -1.0);
        assert_eq!(wipe_wire(&barn).1[..4], [2.0, 0.0, 1.0, 1.0]);
        let checker = Wipe {
            pattern: WipePattern::Checker { cells: 9999 },
            amount: f32::NAN,
            softness: f32::INFINITY,
        };
        assert_eq!(wipe_wire(&checker).1[..4], [5.0, 0.0, 0.0, 256.0]);
        let linear = Wipe::new(WipePattern::Linear { angle: f32::NAN }, 0.5);
        assert_eq!(wipe_wire(&linear).1[..4], [0.0, 0.5, 1.0, 0.0]);
        assert_eq!(wipe_wire(&Wipe::new(WipePattern::Iris, 0.0)).1[0], 3.0);
        assert_eq!(wipe_wire(&Wipe::new(WipePattern::Clock, 0.0)).1[0], 4.0);
    }
}
