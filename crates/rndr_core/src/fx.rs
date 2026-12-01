//! Built-in effects for any laid-out node: [`Glow`], [`Shimmer`], [`Grain`],
//! [`MeshGradient`], [`ColorField`], [`Aurora`] and [`Sparkles`]. Put one on a node like a colour or a border; the
//! renderer draws it with no registration.
//!
//! Each effect follows the node's rect, [`crate::Radius`] and
//! [`crate::CornerSmoothing`]. A glow spreads beyond the node and is drawn
//! behind it; a mesh gradient fills the node and a shimmer sweeps across it,
//! both under its children; grain is drawn over the node and its children.
//! Under reduced motion a glow's pulse, animated grain and a mesh gradient's
//! drift hold still, and a shimmer, which has no still form, is hidden.
//! Layout and hit testing are unchanged.
//!
//! Under the hood each effect is an [`crate::EffectSlot`] with a reserved id
//! in [`RESERVED`]: keep app effect ids out of that range.
use crate::world::{Component, World};
use crate::{Color, Entity};

impl Component for Glow {}
impl Component for Shimmer {}
impl Component for Grain {}
impl Component for MeshGradient {}
impl Component for ColorField {}
impl Component for Aurora {}
impl Component for Sparkles {}
impl Component for MotionBlur {}
impl Component for Tracked {}

/// Effect slot ids reserved for the built-in effects.
pub const RESERVED: std::ops::RangeInclusive<u64> = 0xF0F0_0000_0000_0000..=0xF0F0_0000_0000_FFFF;
/// Slot id of [`Glow`].
pub const GLOW: u64 = 0xF0F0_0000_0000_0001;
/// Slot id of [`Shimmer`].
pub const SHIMMER: u64 = 0xF0F0_0000_0000_0002;
/// Slot id of [`Grain`].
pub const GRAIN: u64 = 0xF0F0_0000_0000_0003;
/// Slot id of [`MeshGradient`].
pub const MESH_GRADIENT: u64 = 0xF0F0_0000_0000_0004;
/// Slot id of [`ColorField`].
pub const COLOR_FIELD: u64 = 0xF0F0_0000_0000_0005;
/// Slot id of [`Aurora`].
pub const AURORA: u64 = 0xF0F0_0000_0000_0006;
/// Slot id of [`Sparkles`].
pub const SPARKLES: u64 = 0xF0F0_0000_0000_0007;

/// A soft coloured halo around the node, drawn behind it. Like a box shadow
/// it is clipped by the node's parent, so leave the parent room around it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glow {
    /// Halo colour. Alpha is ignored; see [`Self::intensity`].
    pub color: Color,
    /// How far the halo spreads, in logical points (1–96).
    pub radius: f32,
    /// Peak opacity at the node's edge, `0..=1`.
    pub intensity: f32,
    /// Breathe slowly between 70% and 100% intensity.
    pub pulse: bool,
}
impl Glow {
    /// A steady 18-point glow at 60% intensity.
    pub fn new(color: Color) -> Self {
        Self {
            color,
            radius: 18.0, // design-lint: Glow falloff reach in points, not a UI corner.
            intensity: 0.6,
            pulse: false,
        }
    }
    /// Spread in logical points.
    pub fn radius(mut self, points: f32) -> Self {
        self.radius = points;
        self
    }
    /// Peak opacity, `0..=1`.
    pub fn intensity(mut self, amount: f32) -> Self {
        self.intensity = amount;
        self
    }
    /// Breathe slowly.
    pub fn pulsing(mut self) -> Self {
        self.pulse = true;
        self
    }
}

/// A soft highlight band that sweeps across the node, such as a loading
/// placeholder. Drawn over the node's fill, under its children.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shimmer {
    /// Highlight colour. Alpha is ignored; see [`Self::strength`].
    pub color: Color,
    /// Seconds per sweep (0.3–10).
    pub period: f32,
    /// Peak opacity of the band, `0..=1`.
    pub strength: f32,
}
impl Shimmer {
    /// A 1.6-second sweep at 12% strength.
    pub fn new(color: Color) -> Self {
        Self {
            color,
            period: 1.6,
            strength: 0.12,
        }
    }
    /// Seconds per sweep.
    pub fn period(mut self, seconds: f32) -> Self {
        self.period = seconds;
        self
    }
    /// Peak opacity of the band.
    pub fn strength(mut self, amount: f32) -> Self {
        self.strength = amount;
        self
    }
}

/// Film grain over the node and its children.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grain {
    /// Opacity of the grain, `0..=1`. Around 0.05–0.15 reads as texture.
    pub amount: f32,
    /// Grain size in logical points (0.5–8).
    pub size: f32,
    /// Re-roll the grain 24 times a second, like film.
    pub animated: bool,
}
impl Grain {
    /// Still, one-point grain at 8%.
    pub fn new(amount: f32) -> Self {
        Self {
            amount,
            size: 1.0,
            animated: false,
        }
    }
    /// Grain size in logical points.
    pub fn size(mut self, points: f32) -> Self {
        self.size = points;
        self
    }
    /// Re-roll the grain over time.
    pub fn animated(mut self) -> Self {
        self.animated = true;
        self
    }
}

/// A soft gradient between three colours that drift slowly, filling the
/// node under its children.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshGradient {
    /// The three colours. Alpha is ignored.
    pub colors: [Color; 3],
    /// Let the colours drift.
    pub animated: bool,
}
impl MeshGradient {
    /// A still gradient between `colors`.
    pub fn new(colors: [Color; 3]) -> Self {
        Self {
            colors,
            animated: false,
        }
    }
    /// Let the colours drift.
    pub fn animated(mut self) -> Self {
        self.animated = true;
        self
    }
}

/// An exact colour-picker field filling the node: the saturation/value
/// square for one hue, or a hue strip. Drawn over the node's fill, under its
/// children, computed per pixel in sRGB so a point's colour is exactly the
/// HSV value a picker maps it to (a gradient would blend in linear light).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ColorField {
    /// Saturation left to right, value top to bottom, at `hue` degrees.
    SaturationValue {
        /// Hue in degrees, `0..360`.
        hue: f32,
    },
    /// Every hue at full saturation and value, red to red, left to right.
    Hue,
}

/// Curtains of light: three colours that ripple and drift across the node
/// with soft vertical rays, over its fill and under its children.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aurora {
    /// Curtain colours, back to front. Alpha is ignored.
    pub colors: [Color; 3],
    /// Let the curtains drift.
    pub animated: bool,
}
impl Aurora {
    /// Still curtains in these colours.
    pub fn new(colors: [Color; 3]) -> Self {
        Self {
            colors,
            animated: false,
        }
    }
    /// Let the curtains drift.
    pub fn animated(mut self) -> Self {
        self.animated = true;
        self
    }
}

/// Twinkling four-point stars over the node and its children.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sparkles {
    /// Star colour. Alpha is ignored.
    pub color: Color,
    /// Stars per 100×100 points (1–40).
    pub density: f32,
    /// Largest star's reach in logical points (1–12).
    pub size: f32,
    /// Twinkle.
    pub animated: bool,
}
impl Sparkles {
    /// Still stars, 8 per 100×100 points, up to 5 points across.
    pub fn new(color: Color) -> Self {
        Self {
            color,
            density: 8.0,
            size: 5.0,
            animated: false,
        }
    }
    /// Stars per 100×100 points.
    pub fn density(mut self, per_100pt: f32) -> Self {
        self.density = per_100pt;
        self
    }
    /// Largest star's reach in points.
    pub fn size(mut self, points: f32) -> Self {
        self.size = points;
        self
    }
    /// Twinkle.
    pub fn animated(mut self) -> Self {
        self.animated = true;
        self
    }
}

/// Where a built-in effect is drawn relative to its node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Behind the node's own fill.
    Behind,
    /// Over the node's fill, under its children.
    Fill,
    /// Over the node and its children.
    Over,
}

/// Smears an entity along the way it is moving, as a camera shutter would.
///
/// Each frame the entity's drawn movement is measured, whatever moves it: a
/// spring, a drag, a coasting [`crate::physics::Body`] or a contact. The
/// smear covers `amount` frames' worth of travel at 60 Hz, so 1.0 matches
/// a 1/60 s shutter. Below half a point it draws sharp, and under reduced
/// motion it never smears. The entity is composited as its own layer while
/// it smears.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionBlur {
    /// Frames of travel the smear covers at 60 Hz.
    pub amount: f32,
}

impl Default for MotionBlur {
    fn default() -> Self {
        Self { amount: 1.0 }
    }
}

impl MotionBlur {
    /// A 1/60 s shutter.
    pub fn new() -> Self {
        Self::default()
    }

    /// Cover `frames` frames of travel.
    pub fn amount(mut self, frames: f32) -> Self {
        self.amount = frames;
        self
    }
}

/// Last drawn translation and the velocity measured from it.
#[derive(Clone, Copy, Debug, Default)]
struct Tracked {
    last: Option<([f32; 2], f64)>,
    velocity: [f32; 2],
}

/// Measure how fast each [`MotionBlur`] entity is drawn moving. Runs after
/// motion has written this frame's transforms.
pub(crate) fn track(world: &mut World) {
    let now = crate::motion::clock_seconds_now(world);
    for entity in world.entities_with::<MotionBlur>() {
        let at = world
            .get::<crate::Transform>(entity)
            .map_or([0.0; 2], |t| t.translate);
        let mut tracked = world.get::<Tracked>(entity).copied().unwrap_or_default();
        if let Some((last, then)) = tracked.last {
            let dt = (now - then) as f32;
            if dt > 1.0e-4 {
                tracked.velocity = [(at[0] - last[0]) / dt, (at[1] - last[1]) / dt];
            }
        }
        tracked.last = Some((at, now));
        world.insert(entity, tracked);
    }
}

/// The smear to draw on `entity` this frame, in points: its velocity over
/// the [`MotionBlur`] shutter. Zero when it is still, barely moving, has no
/// `MotionBlur`, or motion is reduced.
pub fn smear(world: &World, entity: Entity) -> [f32; 2] {
    let (Some(blur), Some(tracked)) = (
        world.get::<MotionBlur>(entity),
        world.get::<Tracked>(entity),
    ) else {
        return [0.0; 2];
    };
    if crate::motion::reduced_motion(world) || !blur.amount.is_finite() || blur.amount <= 0.0 {
        return [0.0; 2];
    }
    let s = tracked.velocity.map(|v| v * blur.amount / 60.0);
    if s[0].hypot(s[1]) < 0.5 || !s.iter().all(|v| v.is_finite()) {
        [0.0; 2]
    } else {
        s
    }
}

/// One built-in effect ready to draw: its slot id, stage, wire data and
/// whether it moves. The renderer's built-in shader reads `data` as:
///
/// - glow: `[rgb, radius, corner, intensity]`, intensity negative to pulse;
/// - shimmer: `[rgb, period, corner, strength]`, period negative when still
///   (the shader then draws nothing);
/// - grain: `[amount, size, corner, 1.0 animated / 0.0 still]`;
/// - mesh: `[rgb, rgb, rgb, corner]`, corner `-(corner + 1)` when still;
/// - colour field: `[hue degrees, 0.0 square / 1.0 hue strip, corner, 0.0]`;
/// - aurora: `[rgb, rgb, rgb, corner]`, corner `-(corner + 1)` when still;
/// - sparkles: `[rgb, density, size, corner]`, corner `-(corner + 1)` when still.
///
/// `rgb` is a 24-bit `0xRRGGBB` sRGB integer stored exactly in an `f32`.
/// `corner` is the integer `radius_sixteenths * 16 + smoothing_fifteenths`,
/// also exact in an `f32`: the radius in 1/16 logical points and the
/// [`crate::CornerSmoothing`] amount in fifteenths. Other lengths are logical
/// points. `still` is set under reduced motion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drawn {
    /// Reserved slot id.
    pub id: u64,
    /// Depth relative to the node.
    pub stage: Stage,
    /// Wire data, as above.
    pub data: [f32; 4],
    /// The effect changes over time and is not held still.
    pub moving: bool,
}

/// `0xRRGGBB` of a colour's sRGB channels, exact in an `f32`.
pub fn pack_rgb(c: Color) -> f32 {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    ((byte(c.r) << 16) | (byte(c.g) << 8) | byte(c.b)) as f32
}

fn bounded(v: f32, low: f32, high: f32) -> f32 {
    if v.is_finite() {
        v.clamp(low, high)
    } else {
        low
    }
}

/// The packed `corner` wire value of [`Drawn`].
fn pack_corner(radius: f32, smoothing: f32) -> f32 {
    let radius = (bounded(radius, 0.0, 4096.0) * 16.0).round();
    let smoothing = (bounded(smoothing, 0.0, 1.0) * 15.0).round();
    radius * 16.0 + smoothing
}

/// The built-in effects on `entity`, with its corner radius in logical
/// points; its [`crate::CornerSmoothing`] is read from the world. `still`
/// holds moving effects still (reduced motion). Effects at zero strength are
/// left out.
pub fn drawn(world: &World, entity: Entity, corner: f32, still: bool) -> Vec<Drawn> {
    let smoothing = world
        .get::<crate::CornerSmoothing>(entity)
        .map_or(0.0, |s| s.amount());
    let corner = pack_corner(corner, smoothing);
    let mut out = Vec::new();
    if let Some(g) = world.get::<Glow>(entity) {
        let intensity = bounded(g.intensity, 0.0, 1.0);
        let pulse = g.pulse && !still;
        if intensity > 0.0 {
            out.push(Drawn {
                id: GLOW,
                stage: Stage::Behind,
                data: [
                    pack_rgb(g.color),
                    bounded(g.radius, 1.0, 96.0),
                    corner,
                    if pulse { -intensity } else { intensity },
                ],
                moving: pulse,
            });
        }
    }
    if let Some(m) = world.get::<MeshGradient>(entity) {
        let moving = m.animated && !still;
        out.push(Drawn {
            id: MESH_GRADIENT,
            stage: Stage::Fill,
            data: [
                pack_rgb(m.colors[0]),
                pack_rgb(m.colors[1]),
                pack_rgb(m.colors[2]),
                if moving { corner } else { -(corner + 1.0) },
            ],
            moving,
        });
    }
    if let Some(field) = world.get::<ColorField>(entity) {
        let (hue, kind) = match *field {
            ColorField::SaturationValue { hue } => {
                (bounded(hue.rem_euclid(360.0), 0.0, 360.0), 0.0)
            }
            ColorField::Hue => (0.0, 1.0),
        };
        out.push(Drawn {
            id: COLOR_FIELD,
            stage: Stage::Fill,
            data: [hue, kind, corner, 0.0],
            moving: false,
        });
    }
    if let Some(a) = world.get::<Aurora>(entity) {
        let moving = a.animated && !still;
        out.push(Drawn {
            id: AURORA,
            stage: Stage::Fill,
            data: [
                pack_rgb(a.colors[0]),
                pack_rgb(a.colors[1]),
                pack_rgb(a.colors[2]),
                if moving { corner } else { -(corner + 1.0) },
            ],
            moving,
        });
    }
    if let Some(s) = world.get::<Shimmer>(entity) {
        let strength = bounded(s.strength, 0.0, 1.0);
        let period = bounded(s.period, 0.3, 10.0);
        if strength > 0.0 {
            out.push(Drawn {
                id: SHIMMER,
                stage: Stage::Fill,
                data: [
                    pack_rgb(s.color),
                    if still { -period } else { period },
                    corner,
                    strength,
                ],
                moving: !still,
            });
        }
    }
    if let Some(g) = world.get::<Grain>(entity) {
        let amount = bounded(g.amount, 0.0, 1.0);
        let moving = g.animated && !still;
        if amount > 0.0 {
            out.push(Drawn {
                id: GRAIN,
                stage: Stage::Over,
                data: [
                    amount,
                    bounded(g.size, 0.5, 8.0),
                    corner,
                    if moving { 1.0 } else { 0.0 },
                ],
                moving,
            });
        }
    }
    if let Some(sp) = world.get::<Sparkles>(entity) {
        let moving = sp.animated && !still;
        out.push(Drawn {
            id: SPARKLES,
            stage: Stage::Over,
            data: [
                pack_rgb(sp.color),
                bounded(sp.density, 1.0, 40.0),
                bounded(sp.size, 1.0, 12.0),
                if moving { corner } else { -(corner + 1.0) },
            ],
            moving,
        });
    }
    out
}

/// Some shown node has a built-in effect that moves on its own.
pub(crate) fn animating(world: &World) -> bool {
    if crate::motion::reduced_motion(world) {
        return false;
    }
    let moves = |e: Entity| {
        world
            .get::<Glow>(e)
            .is_some_and(|g| g.pulse && g.intensity > 0.0)
            || world.get::<Shimmer>(e).is_some_and(|s| s.strength > 0.0)
            || world
                .get::<Grain>(e)
                .is_some_and(|g| g.animated && g.amount > 0.0)
            || world.get::<MeshGradient>(e).is_some_and(|m| m.animated)
            || world.get::<Aurora>(e).is_some_and(|a| a.animated)
            || world.get::<Sparkles>(e).is_some_and(|s| s.animated)
    };
    let mut candidates = world.entities_with::<Glow>();
    candidates.extend(world.entities_with::<Shimmer>());
    candidates.extend(world.entities_with::<Grain>());
    candidates.extend(world.entities_with::<MeshGradient>());
    candidates.extend(world.entities_with::<Aurora>());
    candidates.extend(world.entities_with::<Sparkles>());
    candidates
        .into_iter()
        .any(|e| moves(e) && world.get::<crate::Rect>(e).is_some() && crate::slot::shown(world, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_pack_exactly_and_still_flags_ride_the_sign() {
        assert_eq!(pack_rgb(Color::rgb(1.0, 0.0, 0.5)), 0xFF0080 as f32);
        assert_eq!(pack_rgb(Color::rgb(1.0, 1.0, 1.0)) as u32, 0xFFFFFF);
        let mut w = World::new();
        let e = w.spawn((
            Glow::new(Color::rgb(0.2, 0.4, 1.0)).pulsing(),
            Shimmer::new(Color::rgb(1.0, 1.0, 1.0)),
            Grain::new(0.1).animated(),
            MeshGradient::new([Color::rgb(1.0, 0.0, 0.0); 3]).animated(),
        ));
        let moving = drawn(&w, e, 12.0, false);
        assert_eq!(moving.len(), 4);
        assert!(moving.iter().all(|d| d.moving));
        assert!(moving[0].data[3] < 0.0, "pulse");
        assert_eq!(moving[1].data[3], 12.0 * 256.0, "mesh corner");
        let still = drawn(&w, e, 12.0, true);
        assert!(still.iter().all(|d| !d.moving));
        assert!(still[0].data[3] > 0.0);
        assert_eq!(still[1].data[3], -(12.0 * 256.0 + 1.0));
        assert!(still[2].data[1] < 0.0, "still shimmer");
        assert_eq!(still[3].data[3], 0.0);
        // Order is depth order: behind, fill, fill, over.
        let stages: Vec<_> = still.iter().map(|d| d.stage).collect();
        assert_eq!(
            stages,
            [Stage::Behind, Stage::Fill, Stage::Fill, Stage::Over]
        );
        w.insert(e, crate::CornerSmoothing::CONTINUOUS);
        let smooth = drawn(&w, e, 12.5, false);
        let packed = smooth[0].data[2] as u32;
        assert_eq!(smooth[0].data[2], packed as f32, "exact in f32");
        assert_eq!((packed >> 4, packed & 15), (200, 9), "12.5 pt at 9/15");
        let quiet = w.spawn((Glow::new(Color::rgb(1.0, 1.0, 1.0)).intensity(0.0),));
        assert!(drawn(&w, quiet, 0.0, false).is_empty());
    }

    #[test]
    fn a_colour_field_fills_with_its_hue_and_kind() {
        let mut w = World::new();
        let e = w.spawn((ColorField::SaturationValue { hue: 400.0 },));
        let d = drawn(&w, e, 10.0, false);
        assert_eq!(d.len(), 1);
        assert_eq!(
            (d[0].id, d[0].stage, d[0].moving),
            (COLOR_FIELD, Stage::Fill, false)
        );
        assert_eq!((d[0].data[0], d[0].data[1]), (40.0, 0.0), "hue wraps");
        w.insert(e, ColorField::Hue);
        assert_eq!(drawn(&w, e, 10.0, false)[0].data[1], 1.0);
    }

    #[test]
    fn aurora_and_sparkles_pack_and_hold_still() {
        let mut w = World::new();
        let c = Color::rgb(0.2, 0.9, 0.6);
        let e = w.spawn((
            Aurora::new([c; 3]).animated(),
            Sparkles::new(c).density(99.0).size(0.1).animated(),
        ));
        let moving = drawn(&w, e, 8.0, false);
        assert_eq!(moving.len(), 2);
        assert_eq!((moving[0].id, moving[0].stage), (AURORA, Stage::Fill));
        assert_eq!((moving[1].id, moving[1].stage), (SPARKLES, Stage::Over));
        assert!(moving.iter().all(|d| d.moving && d.data[3] >= 0.0));
        assert_eq!(
            (moving[1].data[1], moving[1].data[2]),
            (40.0, 1.0),
            "clamped"
        );
        let still = drawn(&w, e, 8.0, true);
        assert!(still.iter().all(|d| !d.moving && d.data[3] < 0.0));
    }
}
