//! Motion runtime: animated [`Opacity`] and [`Transform`] for any entity,
//! plus [`Blur`] and [`BackdropBlur`] once [`Prop::Blur`] or
//! [`Prop::BackdropBlur`] is targeted, and a [`crate::Material`]'s presence
//! once [`Prop::GlassPresence`] is.
//!
//! Application code states targets with [`animate`], [`enter`], and [`exit`].
//! Every frame, after layout, the runtime samples each running animation at
//! the frame time and writes the entity's [`Opacity`] and [`Transform`], which
//! paint composites and hit testing follows. While an entity carries
//! [`Motion`], those two components are owned by the runtime; write targets
//! through this module instead.
//!
//! Curves are evaluated in closed form, so a value at a given time does not
//! depend on the frame rate, and a test can step a [`crate::ManualClock`] to
//! any time. Retargeting mid-flight keeps the presented value and velocity.
//! Nothing animates on its own on first mount, and an unchanged target keeps
//! the motion already running.
//!
//! [`LayoutMotion`] makes an entity glide when layout moves it within its
//! parent, and grow or shrink when layout resizes it. [`exit`] keeps an
//! entity drawn, and in layout, until its exit settles, then despawns it.
//!
//! [`animate_color`] blends fills, border colours and label colours in
//! OKLab. [`play`] runs a [`Keyframes`] track on a property. [`PressScale`]
//! shrinks an element while a press on it is held. [`fly`] hands one
//! element's drawn geometry, fill and corners to another, which then moves to
//! its own layout.
//!
//! [`replace`] swaps one element for another in place, blurring or
//! dissolving between them; [`Prop::Radius`] morphs corners.
//!
//! [`Stagger`] offsets one motion across a group: [`stagger_enter`],
//! [`stagger_exit`] and [`stagger_animate`] cascade a list in, out or to a
//! new value as one gesture.
//!
//! [`scroll_to`] glides a [`Scroll`](crate::Scroll) port; [`ScrollPhysics`] adds fling and
//! rubber-banding to pointer drags.
//!
//! [`animate_value`] animates a number of the application's own, named by a
//! key rather than an entity, for what a painter draws itself.
//!
//! [`MotionSettings`] turns on reduced motion (offsets, scale, and rotation
//! jump; opacity takes a short fade) and scales motion time.
//!
//! ```
//! use std::time::Duration;
//! use rndr_core::motion::{self, Prop, Spring};
//! use rndr_core::{Layout, Opacity, Sim};
//!
//! let mut sim = Sim::new();
//! let card = sim.world().spawn((Layout::column(),));
//! motion::animate(sim.world(), card, Prop::Opacity, 0.0, Spring::SMOOTH);
//! sim.update();
//! sim.advance(Duration::from_millis(100));
//! sim.update();
//! let mid = sim.world().get::<Opacity>(card).unwrap().0;
//! assert!(mid > 0.0 && mid < 1.0);
//! sim.advance(Duration::from_secs(2));
//! sim.update();
//! assert_eq!(sim.world().get::<Opacity>(card).unwrap().0, 0.0);
//! assert!(!motion::animating(sim.world()));
//! ```

mod color;
mod curve;
mod keyframes;
mod scroll;
mod sequence;
mod stagger;
mod track;
mod values;
mod velocity;

use std::time::Duration;

pub use color::ColorProp;
pub use curve::{Anim, Curve, Easing, Spring};
use keyframes::Script;
pub use keyframes::{Keyframes, Repeat};
pub(crate) use scroll::{
    catch as scroll_catch, drag as scroll_drag, presented_offset as scroll_offset,
    release as scroll_release,
};
pub use scroll::{is_scrolling, scroll_by, scroll_to, ScrollPhysics};
pub use sequence::{
    cancel_sequence, is_sequencing, sequence, Sequence, SequenceFinished, SequenceId, Step,
};
pub use stagger::{stagger_animate, stagger_enter, stagger_exit, Stagger, StaggerFrom};
use track::{Eps, Lane};
pub use values::{animate_value, forget_value, set_value, value_of};
pub use velocity::VelocityTracker;

use crate::compose::{BackdropBlur, Blur, Opacity, Transform};
use crate::decor::Corners;
use crate::entity::Entity;
use crate::event::Event;
use crate::hierarchy::Parent;
use crate::layout::{Clip, Rect};
use crate::style::{Border, Color, Label};
use crate::world::{Component, World};

/// An animatable property.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Prop {
    /// Group opacity, `0.0..=1.0`.
    Opacity,
    /// Horizontal offset in logical points.
    X,
    /// Vertical offset in logical points.
    Y,
    /// Both scale factors. Reading it returns [`Prop::ScaleX`].
    Scale,
    /// Horizontal scale factor.
    ScaleX,
    /// Vertical scale factor.
    ScaleY,
    /// Rotation in radians, clockwise on screen.
    Rotate,
    /// [`Blur`] sigma in logical points.
    Blur,
    /// [`BackdropBlur`] sigma in logical points.
    BackdropBlur,
    /// [`crate::Material::presence`], `0.0..=1.0`: glass that appears by
    /// lensing. Ignored on an entity without a material. Jumps under
    /// reduced motion.
    GlassPresence,
    /// Uniform corner radius ([`crate::Radius`]) in logical points: a card
    /// rounding into a pill, a square into a circle. Jumps under reduced
    /// motion.
    Radius,
    /// [`crate::filter::Dissolve`] amount, `0.0` whole to `1.0` gone: the
    /// node and its children break up in a fine noise pattern. A short fade
    /// under reduced motion.
    Dissolve,
    /// [`crate::light::Elevation`] in logical points: a lifted node's
    /// shadow lengthens and softens as it rises. Animates under reduced
    /// motion too: it moves nothing.
    Elevation,
    /// [`crate::Perspective::rotate_x`] in radians: the top edge tips away.
    /// Keeps the entity's own distance, pivot and backface. Jumps under
    /// reduced motion.
    RotateX,
    /// [`crate::Perspective::rotate_y`] in radians: the right edge turns
    /// away. Keeps the entity's own distance, pivot and backface. Jumps
    /// under reduced motion.
    RotateY,
    /// [`crate::filter::Wipe::amount`], `0.0` whole to `1.0` gone, along the
    /// entity's own [`crate::filter::WipePattern`] (a left-to-right edge
    /// when it has none). A short fade under reduced motion.
    Wipe,
}

const OPACITY: usize = 0;
const X: usize = 1;
const Y: usize = 2;
const SCALE_X: usize = 3;
const SCALE_Y: usize = 4;
const ROTATE: usize = 5;
const FLOW_X: usize = 6;
const FLOW_Y: usize = 7;
const FLOW_W: usize = 8;
const FLOW_H: usize = 9;
const PRESS: usize = 10;
const BLUR: usize = 11;
const BACKDROP: usize = 12;
const PRESENCE: usize = 13;
const RADIUS: usize = 14;
const DISSOLVE: usize = 15;
const ELEVATION: usize = 16;
const ROTATE_X: usize = 17;
const ROTATE_Y: usize = 18;
const WIPE: usize = 19;
const LANES: usize = 20;

/// The value an enter transition returns `lane` to.
fn rest(lane: usize) -> f32 {
    match lane {
        OPACITY | SCALE_X | SCALE_Y => 1.0,
        _ => 0.0,
    }
}

impl Prop {
    fn lanes(self) -> &'static [usize] {
        match self {
            Self::Opacity => &[OPACITY],
            Self::X => &[X],
            Self::Y => &[Y],
            Self::Scale => &[SCALE_X, SCALE_Y],
            Self::ScaleX => &[SCALE_X],
            Self::ScaleY => &[SCALE_Y],
            Self::Rotate => &[ROTATE],
            Self::Blur => &[BLUR],
            Self::BackdropBlur => &[BACKDROP],
            Self::GlassPresence => &[PRESENCE],
            Self::Radius => &[RADIUS],
            Self::Dissolve => &[DISSOLVE],
            Self::Elevation => &[ELEVATION],
            Self::RotateX => &[ROTATE_X],
            Self::RotateY => &[ROTATE_Y],
            Self::Wipe => &[WIPE],
        }
    }
}

fn eps(lane: usize) -> Eps {
    match lane {
        OPACITY | PRESENCE | DISSOLVE | WIPE => Eps {
            pos: 1.0e-3,
            vel: 1.0e-2,
        },
        X | Y | FLOW_X | FLOW_Y | FLOW_W | FLOW_H | BLUR | BACKDROP | RADIUS | ELEVATION => Eps {
            pos: 0.01,
            vel: 0.1,
        },
        _ => Eps {
            pos: 1.0e-4,
            vel: 1.0e-3,
        },
    }
}

impl Component for Motion {}
impl Component for LayoutMotion {}
impl Component for PressScale {}

/// Animation state for one entity. Inserted by the functions in this module.
#[derive(Clone, Debug)]
pub struct Motion {
    lanes: [Lane; LANES],
    exiting: bool,
    active: bool,
    flow: Option<[f32; 2]>,
    size: Option<[f32; 2]>,
    /// Layout's own rect while [`Rect`] holds the presented size.
    resting: Option<Rect>,
    colors: [Option<[Lane; 4]>; 3],
    scripts: Vec<Script>,
    pressed: bool,
    flight: Option<Flight>,
    corners: Option<[Lane; 4]>,
    /// Lanes a target was set on, one bit each. Blur components are written
    /// only once their lane is targeted, so a `Blur` the app sets itself on
    /// an entity animating something else is left alone.
    targeted: u32,
}

/// Where a [`fly`] starts, captured from the entity it leaves.
#[derive(Clone, Copy, Debug)]
struct Flight {
    start: Rect,
    fill: Option<Color>,
    corners: [f32; 4],
    anim: Anim,
}

impl Motion {
    fn from_world(world: &World, entity: Entity) -> Self {
        let opacity = world.get::<Opacity>(entity).map_or(1.0, |o| o.0);
        let t = world.get::<Transform>(entity).copied().unwrap_or_default();
        let turn = world
            .get::<crate::Perspective>(entity)
            .copied()
            .unwrap_or(crate::Perspective::FLAT);
        let values = [
            opacity,
            t.translate[0],
            t.translate[1],
            t.scale[0],
            t.scale[1],
            t.rotate,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
            world.get::<Blur>(entity).map_or(0.0, |b| b.0),
            world.get::<BackdropBlur>(entity).map_or(0.0, |b| b.0),
            world
                .get::<crate::Material>(entity)
                .map_or(1.0, |m| m.presence_amount()),
            world.get::<crate::Radius>(entity).map_or(0.0, |r| r.0),
            world
                .get::<crate::filter::Dissolve>(entity)
                .map_or(0.0, |d| d.0),
            world
                .get::<crate::light::Elevation>(entity)
                .map_or(0.0, |e| e.points()),
            turn.rotate_x,
            turn.rotate_y,
            world
                .get::<crate::filter::Wipe>(entity)
                .map_or(0.0, |w| w.amount),
        ];
        Self {
            lanes: std::array::from_fn(|lane| Lane::new(values[lane], eps(lane))),
            exiting: false,
            active: false,
            flow: None,
            size: None,
            resting: None,
            colors: [None; 3],
            scripts: Vec::new(),
            pressed: false,
            flight: None,
            corners: None,
            targeted: 0,
        }
    }

    /// An [`exit`] is running; the entity despawns when it settles.
    pub fn is_exiting(&self) -> bool {
        self.exiting
    }

    fn cancel(&mut self, lanes: &[usize]) {
        for &lane in lanes {
            self.targeted |= 1 << lane;
        }
        self.scripts.retain(|s| !lanes.contains(&s.lane));
    }
}

/// Which point of an entity's content stays put while its presented size
/// moves, during a [`fly`] or a [`LayoutMotion`] resize: `[0, 0]` is the
/// top-left (the default), `[0.5, 0.5]` the centre.
///
/// The content is laid out at the final size and the clip reveals it. With
/// the centre anchored, a thumbnail flying open shows the middle of the full
/// view growing outward, like an image cropped to fill, instead of its
/// top-left corner. The flight's path is unchanged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CropAnchor(
    /// Fractions of the width and height.
    pub [f32; 2],
);

impl CropAnchor {
    /// Content stays put at its top-left corner.
    pub const TOP_LEFT: Self = Self([0.0, 0.0]);
    /// Content stays centred in the growing or shrinking frame.
    pub const CENTER: Self = Self([0.5, 0.5]);

    fn of(world: &World, entity: Entity) -> [f32; 2] {
        world.get::<CropAnchor>(entity).map_or([0.0; 2], |a| {
            a.0.map(|v| {
                if v.is_finite() {
                    v.clamp(0.0, 1.0)
                } else {
                    0.0
                }
            })
        })
    }
}

impl Component for CropAnchor {}

/// Glide when layout moves this entity within its parent, and grow or
/// shrink when layout resizes it.
///
/// A jump in position or size is absorbed into an offset that animates back
/// to zero with the [`Anim`]. The first layout never animates and a scroll
/// offset on the parent is ignored. While the size moves, the entity's own
/// fill, border and clip are drawn at the presented size, anchored at the
/// top-left corner; children are laid out at the final size and the clip
/// reveals or hides them. Layout, input and hit testing see the final size.
/// A recycled virtual-list row would glide between items; leave it off there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutMotion(
    /// Curve for the glide.
    pub Anim,
);

/// Shrink this entity and its children to the factor while a primary press
/// that started on it is held and the pointer is over it, then spring back.
///
/// `PressScale(0.97)` suits buttons and cards. Moving out of the entity
/// while held springs it back; moving in again presses it again. The scale
/// multiplies [`Prop::Scale`], layout is untouched, and reduced motion turns
/// it off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PressScale(
    /// Scale while pressed.
    pub f32,
);

impl Default for PressScale {
    fn default() -> Self {
        Self(0.97)
    }
}

impl Default for LayoutMotion {
    fn default() -> Self {
        Self(Anim::new(Curve::Spring(Spring::new(0.35, 0.0))))
    }
}

/// App-wide motion policy.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionSettings {
    /// Offsets, scale, rotation, and layout glides change instantly. Opacity
    /// changes take a 0.18 s ease-in-out fade. The OS setting in
    /// [`crate::SystemAppearance::reduced_motion`] also turns this on.
    pub reduced_motion: bool,
    /// Multiplier on motion time. `0.25` is slow motion; `0.0` pauses.
    pub time_scale: f32,
}

impl Default for MotionSettings {
    fn default() -> Self {
        Self {
            reduced_motion: false,
            time_scale: 1.0,
        }
    }
}

/// Every running animation on `entity` has settled. `removed` means an
/// [`exit`] finished and the entity was despawned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MotionSettled {
    /// The entity whose motion settled.
    pub entity: Entity,
    /// The entity was despawned after its exit.
    pub removed: bool,
}

impl Event for MotionSettled {}

/// Motion time in seconds and the number of moving entities.
#[derive(Clone, Copy, Debug, Default)]
struct MotionClock {
    now: f64,
    seen: Duration,
    active: usize,
    scrolling: usize,
}

fn now(world: &mut World) -> f64 {
    if world.resource::<MotionClock>().is_none() {
        world.insert_resource(MotionClock::default());
    }
    world
        .resource::<MotionClock>()
        .map_or(0.0, |clock| clock.now)
}

/// Motion time in seconds, starting the clock if needed.
pub(crate) fn clock_seconds(world: &mut World) -> f64 {
    now(world)
}

/// Motion time in seconds, or zero before the clock starts.
pub(crate) fn clock_seconds_now(world: &World) -> f64 {
    world
        .resource::<MotionClock>()
        .map_or(0.0, |clock| clock.now)
}

/// Any of `props` on `entity` is still moving or waiting to start.
pub(crate) fn props_moving(world: &World, entity: Entity, props: &[Prop]) -> bool {
    let now = world
        .resource::<MotionClock>()
        .map_or(0.0, |clock| clock.now);
    let Some(motion) = world.get::<Motion>(entity) else {
        return false;
    };
    props.iter().flat_map(|p| p.lanes()).any(|&lane| {
        motion.lanes[lane].is_moving(now) || motion.scripts.iter().any(|s| s.lane == lane)
    })
}

/// Whether motion is reduced, by [`MotionSettings`] or the system setting.
pub fn reduced_motion(world: &World) -> bool {
    settings(world).reduced_motion
}

fn settings(world: &World) -> MotionSettings {
    let mut settings = world
        .resource::<MotionSettings>()
        .copied()
        .unwrap_or_default();
    settings.reduced_motion |= crate::appearance::system_appearance(world).reduced_motion;
    settings
}

fn motion_mut(world: &mut World, entity: Entity) -> Option<&mut Motion> {
    if !world.is_alive(entity) {
        return None;
    }
    if !world.has::<Motion>(entity) {
        let motion = Motion::from_world(world, entity);
        world.insert(entity, motion);
    }
    world.get_mut::<Motion>(entity)
}

fn policy(world: &World, lanes: &[usize], anim: Anim) -> Anim {
    if !settings(world).reduced_motion {
        return anim;
    }
    // Height moves nothing on screen, only its shadow: it keeps its curve.
    if lanes == [ELEVATION] {
        return anim;
    }
    if lanes == [OPACITY] || lanes == [DISSOLVE] {
        Anim {
            curve: Curve::tween(0.18, Easing::EaseInOut),
            velocity: None,
            ..anim
        }
    } else {
        Anim {
            curve: Curve::Instant,
            velocity: None,
            ..anim
        }
    }
}

/// Animate `prop` on `entity` to `target`. The motion starts from the value
/// and velocity presented now; [`Anim::velocity`] replaces the velocity.
pub fn animate(world: &mut World, entity: Entity, prop: Prop, target: f32, anim: impl Into<Anim>) {
    let anim = policy(world, prop.lanes(), anim.into());
    let now = now(world);
    if let Some(motion) = motion_mut(world, entity) {
        motion.cancel(prop.lanes());
        for &lane in prop.lanes() {
            motion.lanes[lane].animate(now, target, anim);
        }
        motion.active = true;
    }
}

/// Jump `prop` on `entity` to `value`, stopping its animation. Use this
/// while a gesture drives the value directly, then [`animate`] on release.
pub fn set(world: &mut World, entity: Entity, prop: Prop, value: f32) {
    if let Some(motion) = motion_mut(world, entity) {
        motion.cancel(prop.lanes());
        for &lane in prop.lanes() {
            motion.lanes[lane].set(value);
        }
        motion.active = true;
    }
}

/// Value of `prop` presented at the current motion time. `None` when the
/// entity has no [`Motion`].
pub fn value(world: &World, entity: Entity, prop: Prop) -> Option<f32> {
    let now = world
        .resource::<MotionClock>()
        .map_or(0.0, |clock| clock.now);
    let motion = world.get::<Motion>(entity)?;
    Some(motion.lanes[prop.lanes()[0]].sample(now).0)
}

/// Target of `prop`. `None` when the entity has no [`Motion`].
pub fn target(world: &World, entity: Entity, prop: Prop) -> Option<f32> {
    let motion = world.get::<Motion>(entity)?;
    Some(motion.lanes[prop.lanes()[0]].target)
}

/// Play `track` on `prop`, starting from the value presented now. Any
/// animation already on `prop` stops; a later [`animate`], [`set`] or
/// [`play`] on it stops the track. Tracks started on several properties in
/// the same frame share a start time, so their delays sequence them.
///
/// Under reduced motion a finite track goes straight to its final value
/// (opacity with a short fade) and an endless track holds still.
pub fn play(world: &mut World, entity: Entity, prop: Prop, track: &Keyframes) {
    let now = now(world);
    if settings(world).reduced_motion {
        let start = value(world, entity, prop)
            .unwrap_or_else(|| Motion::from_world(world, entity).lanes[prop.lanes()[0]].target);
        match track.final_value(start) {
            Some(end) => animate(world, entity, prop, end, Curve::Instant),
            None => {
                if let Some(motion) = motion_mut(world, entity) {
                    motion.cancel(prop.lanes());
                }
            }
        }
        return;
    }
    let Some(motion) = motion_mut(world, entity) else {
        return;
    };
    motion.cancel(prop.lanes());
    for &lane in prop.lanes() {
        let (start, _) = motion.lanes[lane].sample(now);
        if let Some(mut script) = track.script(lane, start, now) {
            script.advance(&mut motion.lanes[lane], now);
            motion.scripts.push(script);
        }
    }
    motion.active = true;
}

/// A [`play`] track is still running on `prop`.
pub fn is_playing(world: &World, entity: Entity, prop: Prop) -> bool {
    world
        .get::<Motion>(entity)
        .is_some_and(|m| m.scripts.iter().any(|s| prop.lanes().contains(&s.lane)))
}

fn current_color(world: &World, entity: Entity, prop: ColorProp) -> Option<Color> {
    match prop {
        ColorProp::Fill => world.get::<Color>(entity).copied(),
        ColorProp::Border => world.get::<Border>(entity).map(|b| b.color),
        ColorProp::Text => world.get::<Label>(entity).and_then(|l| {
            l.color
                .or_else(|| world.resource::<crate::Theme>().map(|t| t.text))
        }),
    }
}

fn color_eps(channel: usize) -> Eps {
    if channel == 3 {
        eps(OPACITY)
    } else {
        Eps {
            pos: 2.0e-4,
            vel: 2.0e-3,
        }
    }
}

/// Animate a colour on `entity` to `target`, blending in OKLab so hues
/// don't pass through grey. A missing fill starts from transparent `target`;
/// [`ColorProp::Border`] needs a [`Border`] and [`ColorProp::Text`] a
/// [`Label`]. Retargeting keeps the presented colour and velocity. The
/// component is written each frame while the colour moves, and left alone
/// once it settles. Under reduced motion the colour takes a short fade.
pub fn animate_color(
    world: &mut World,
    entity: Entity,
    prop: ColorProp,
    target: Color,
    anim: impl Into<Anim>,
) {
    let anim = policy(world, &[OPACITY], anim.into());
    let now = now(world);
    let current = match current_color(world, entity, prop) {
        Some(color) => color,
        None if prop == ColorProp::Fill => Color { a: 0.0, ..target },
        None => return,
    };
    let Some(motion) = motion_mut(world, entity) else {
        return;
    };
    let goal = color::to_lanes(target);
    let lanes = motion.colors[prop.index()].get_or_insert_with(|| {
        let from = color::to_lanes(current);
        std::array::from_fn(|c| Lane::new(from[c], color_eps(c)))
    });
    for (lane, goal) in lanes.iter_mut().zip(goal) {
        lane.animate(now, goal, anim);
    }
    motion.active = true;
}

/// Colour presented at the current motion time while it animates, or the
/// entity's colour otherwise.
pub fn color_value(world: &World, entity: Entity, prop: ColorProp) -> Option<Color> {
    let now = world
        .resource::<MotionClock>()
        .map_or(0.0, |clock| clock.now);
    match world
        .get::<Motion>(entity)
        .and_then(|m| m.colors[prop.index()])
    {
        Some(lanes) => Some(color::from_lanes(lanes.map(|l| l.sample(now).0))),
        None => current_color(world, entity, prop),
    }
}

/// Any animation on `entity` is still running after the last frame.
pub fn is_animating(world: &World, entity: Entity) -> bool {
    world.get::<Motion>(entity).is_some_and(|m| m.active)
}

/// Some entity is still moving and the window is visible. The desktop
/// runner keeps requesting frames while this holds.
pub fn animating(world: &World) -> bool {
    world.resource::<MotionClock>().is_some_and(|clock| {
        clock.active + clock.scrolling > 0
            || sequence::any(world)
            || crate::physics::any_coasting(world)
    }) && crate::window::is_visible(world)
}

/// How an entity appears or leaves, relative to its resting values
/// (opacity 1, no offset, scale 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transition {
    /// Opacity at the hidden end.
    pub opacity: f32,
    /// Scale at the hidden end.
    pub scale: f32,
    /// Offset in logical points at the hidden end.
    pub offset: [f32; 2],
    /// [`Blur`] sigma in logical points at the hidden end; `0.0` does not
    /// blur (and leaves an app's own `Blur` alone).
    pub blur: f32,
    /// [`crate::filter::Dissolve`] amount at the hidden end, `0..=1`; `0.0`
    /// does not dissolve.
    pub dissolve: f32,
    /// Curve between the hidden end and rest.
    pub anim: Anim,
}

impl Transition {
    /// Fade only.
    pub const fn fade() -> Self {
        Self {
            opacity: 0.0,
            scale: 1.0,
            offset: [0.0, 0.0],
            blur: 0.0,
            dissolve: 0.0,
            anim: Anim::new(Curve::Spring(Spring::new(0.3, 0.0))),
        }
    }

    /// Fade through a blur of `sigma` points: the blur-replace look.
    pub const fn blur(sigma: f32) -> Self {
        Self {
            blur: sigma,
            ..Self::fade()
        }
    }

    /// Break up in a noise pattern; opacity stays full, the pattern does it.
    pub const fn dissolve() -> Self {
        Self {
            dissolve: 1.0,
            opacity: 1.0,
            ..Self::fade()
        }
    }

    /// Same transition, also blurring to `sigma` points at the hidden end.
    pub const fn blurred(mut self, sigma: f32) -> Self {
        self.blur = sigma;
        self
    }

    /// Fade and scale from `scale`.
    pub const fn scale(scale: f32) -> Self {
        Self {
            scale,
            ..Self::fade()
        }
    }

    /// Fade and slide from `dx`, `dy` points away.
    pub const fn slide(dx: f32, dy: f32) -> Self {
        Self {
            offset: [dx, dy],
            ..Self::fade()
        }
    }

    /// Same transition with another curve.
    pub const fn with_anim(mut self, anim: Anim) -> Self {
        self.anim = anim;
        self
    }

    /// Lanes and their hidden values. Blur and dissolve join only when
    /// used, so a transition without them leaves those components alone.
    fn hidden(&self) -> Vec<(usize, f32)> {
        let mut lanes = vec![
            (OPACITY, self.opacity),
            (X, self.offset[0]),
            (Y, self.offset[1]),
            (SCALE_X, self.scale),
            (SCALE_Y, self.scale),
        ];
        if self.blur.is_finite() && self.blur > 0.0 {
            lanes.push((BLUR, self.blur));
        }
        if self.dissolve.is_finite() && self.dissolve > 0.0 {
            lanes.push((DISSOLVE, self.dissolve.min(1.0)));
        }
        lanes
    }
}

/// Animate `entity` in from `transition`'s hidden values. An entity in the
/// middle of an [`exit`] turns around from where it is instead.
pub fn enter(world: &mut World, entity: Entity, transition: Transition) {
    let now = now(world);
    let reduced = settings(world).reduced_motion;
    let Some(motion) = motion_mut(world, entity) else {
        return;
    };
    let revive = std::mem::take(&mut motion.exiting);
    motion.cancel(
        &transition
            .hidden()
            .iter()
            .map(|(lane, _)| *lane)
            .collect::<Vec<_>>(),
    );
    for (lane, hidden) in transition.hidden() {
        let rest = rest(lane);
        if hidden == rest && !revive {
            continue;
        }
        if !revive {
            motion.lanes[lane].set(hidden);
        }
        let anim = enter_exit_anim(reduced, lane, transition.anim);
        motion.lanes[lane].animate(now, rest, anim);
    }
    motion.active = true;
}

/// Swap `outgoing` for `incoming` in place, both moving at once: `outgoing`
/// lifts out of layout where it is drawn, as an [`crate::Absolute`] overlay in
/// its parent, and [`exit`]s; `incoming` takes its slot and [`enter`]s. With
/// [`Transition::blur`] this is a blur-replace crossfade; with
/// [`Transition::dissolve`] the old content breaks up over the new.
pub fn replace(world: &mut World, outgoing: Entity, incoming: Entity, transition: Transition) {
    let placed = world.get::<Rect>(outgoing).copied().zip(
        world
            .get::<Parent>(outgoing)
            .and_then(|p| world.get::<Rect>(p.entity).copied()),
    );
    if let Some((r, parent)) = placed {
        world.insert(
            outgoing,
            crate::Absolute {
                left: Some(r.x - parent.x),
                top: Some(r.y - parent.y),
                ..crate::Absolute::default()
            },
        );
        if let Some(layout) = world.get_mut::<crate::Layout>(outgoing) {
            layout.width = crate::Size::Px(r.w);
            layout.height = crate::Size::Px(r.h);
        }
        // As an absolute child it paints after the in-flow incoming one, so
        // it stays on top while it leaves.
    }
    exit(world, outgoing, transition);
    enter(world, incoming, transition);
}

/// Animate `entity` out to `transition`'s hidden values, then despawn it.
/// It stays in layout and hit testing until then; [`enter`] revives it.
pub fn exit(world: &mut World, entity: Entity, transition: Transition) {
    let now = now(world);
    let reduced = settings(world).reduced_motion;
    let Some(motion) = motion_mut(world, entity) else {
        return;
    };
    motion.exiting = true;
    motion.cancel(
        &transition
            .hidden()
            .iter()
            .map(|(lane, _)| *lane)
            .collect::<Vec<_>>(),
    );
    for (lane, hidden) in transition.hidden() {
        let anim = enter_exit_anim(reduced, lane, transition.anim);
        motion.lanes[lane].animate(now, hidden, anim);
    }
    motion.active = true;
}

fn enter_exit_anim(reduced: bool, lane: usize, anim: Anim) -> Anim {
    if !reduced {
        anim
    } else if lane == OPACITY || lane == DISSOLVE || lane == WIPE {
        Anim {
            curve: Curve::tween(0.18, Easing::EaseInOut),
            velocity: None,
            ..anim
        }
    } else {
        Anim {
            curve: Curve::Instant,
            velocity: None,
            ..anim
        }
    }
}

/// Advance motion time from [`crate::Time`]. Runs at the start of a frame,
/// so targets set during the frame start at this frame's time.
pub(crate) fn tick(world: &mut World) {
    let Some(time) = world.resource::<crate::Time>().copied() else {
        return;
    };
    let scale = settings(world).time_scale;
    let scale = if scale.is_finite() {
        f64::from(scale.max(0.0))
    } else {
        1.0
    };
    if world.resource::<MotionClock>().is_none() {
        world.insert_resource(MotionClock {
            seen: time.now,
            ..MotionClock::default()
        });
        return;
    }
    if let Some(clock) = world.resource_mut::<MotionClock>() {
        let delta = time.now.saturating_sub(clock.seen);
        clock.seen = time.now;
        clock.now += delta.as_secs_f64() * scale;
    }
    let scrolling = scroll::drive(world);
    if let Some(clock) = world.resource_mut::<MotionClock>() {
        clock.scrolling = scrolling;
    }
}

/// Hide `from` and start `to` where `from` is drawn: its position, size,
/// fill and corner radii. `to` then moves to its own layout with `anim`
/// (a shared-element flight, like SwiftUI's `matchedGeometryEffect`). Call
/// it in the frame that shows `to`; the flight starts after that frame's
/// layout. `from` is hidden by opacity, so it keeps its layout space and
/// input; flying back with the arguments swapped shows it again. While the
/// size moves, `to`'s children are laid out at its final size and revealed
/// by its clip. Under reduced motion `to` fades in where it is.
pub fn fly(world: &mut World, from: Entity, to: Entity, anim: impl Into<Anim>) {
    let anim = anim.into();
    let start = world.get::<Rect>(from).copied();
    let translate = world
        .get::<Transform>(from)
        .map_or([0.0, 0.0], |t| t.translate);
    let fill = world.get::<Color>(from).copied();
    let corners = world.get::<Corners>(from).map_or([0.0; 4], |c| c.0);
    set(world, from, Prop::Opacity, 0.0);
    if settings(world).reduced_motion {
        set(world, to, Prop::Opacity, 0.0);
        animate(world, to, Prop::Opacity, 1.0, anim);
        return;
    }
    set(world, to, Prop::Opacity, 1.0);
    let Some(start) = start else {
        return;
    };
    if let Some(motion) = motion_mut(world, to) {
        motion.flight = Some(Flight {
            start: Rect {
                x: start.x + translate[0],
                y: start.y + translate[1],
                ..start
            },
            fill,
            corners,
            anim,
        });
        motion.active = true;
    }
}

// Start pending flights from this frame's layout.
fn launch(world: &mut World, now: f64) {
    for entity in world.entities_with::<Motion>() {
        let Some(flight) = world
            .get_mut::<Motion>(entity)
            .and_then(|m| m.flight.take())
        else {
            continue;
        };
        let Some(rect) = world.get::<Rect>(entity).copied() else {
            continue;
        };
        let position = flow_position(world, entity);
        let fill = world.get::<Color>(entity).copied();
        let corners = world.get::<Corners>(entity).map_or([0.0; 4], |c| c.0);
        let Some(motion) = world.get_mut::<Motion>(entity) else {
            continue;
        };
        let anim = flight.anim;
        let start = flight.start;
        let lead = [motion.lanes[X].sample(now).0, motion.lanes[Y].sample(now).0];
        for (lane, from) in [
            (FLOW_X, start.x - rect.x - lead[0]),
            (FLOW_Y, start.y - rect.y - lead[1]),
            (FLOW_W, start.w - rect.w),
            (FLOW_H, start.h - rect.h),
        ] {
            motion.lanes[lane].set(from);
            motion.lanes[lane].animate(now, 0.0, anim);
        }
        motion.flow = position;
        motion.size = Some([rect.w, rect.h]);
        if let (Some(from), Some(goal)) = (flight.fill, fill) {
            let from = color::to_lanes(from);
            let goal = color::to_lanes(goal);
            let mut lanes: [Lane; 4] = std::array::from_fn(|c| Lane::new(from[c], color_eps(c)));
            for (lane, goal) in lanes.iter_mut().zip(goal) {
                lane.animate(now, goal, anim);
            }
            motion.colors[ColorProp::Fill.index()] = Some(lanes);
        }
        if flight.corners != corners {
            let mut lanes: [Lane; 4] = flight.corners.map(|r| Lane::new(r, eps(FLOW_X)));
            for (lane, goal) in lanes.iter_mut().zip(corners) {
                lane.animate(now, goal, anim);
            }
            motion.corners = Some(lanes);
        }
        motion.active = true;
    }
}

/// Absorb layout moves, sample every animation, and write [`Opacity`] and
/// [`Transform`]. Runs after layout, before paint.
pub(crate) fn step(world: &mut World) {
    if world.resource::<MotionClock>().is_none() {
        return;
    }
    let now = now(world);
    let reduced = settings(world).reduced_motion;
    sequence::advance(world, now);
    launch(world, now);
    for (entity, LayoutMotion(anim)) in world
        .query::<LayoutMotion>()
        .into_iter()
        .map(|(e, m)| (e, *m))
        .collect::<Vec<_>>()
    {
        let position = flow_position(world, entity);
        let size = if world.has::<crate::tabs::Hidden>(entity) {
            None
        } else {
            world.get::<Rect>(entity).map(|r| [r.w, r.h])
        };
        let Some(motion) = motion_mut(world, entity) else {
            continue;
        };
        if let (Some(last), Some(size)) = (motion.size, size) {
            let delta = [last[0] - size[0], last[1] - size[1]];
            if !reduced && (delta[0] != 0.0 || delta[1] != 0.0) {
                motion.lanes[FLOW_W].absorb(now, delta[0], anim);
                motion.lanes[FLOW_H].absorb(now, delta[1], anim);
                motion.active = true;
            }
        }
        motion.size = size;
        if let (Some(last), Some(position)) = (motion.flow, position) {
            let delta = [last[0] - position[0], last[1] - position[1]];
            if !reduced && (delta[0] != 0.0 || delta[1] != 0.0) {
                motion.lanes[FLOW_X].absorb(now, delta[0], anim);
                motion.lanes[FLOW_Y].absorb(now, delta[1], anim);
                motion.active = true;
            }
        }
        motion.flow = position;
    }
    press(world, now, reduced);
    let mut active = 0;
    let mut settled = Vec::new();
    let mut removed = Vec::new();
    let mut colors = Vec::new();
    let mut sized = Vec::new();
    let mut radii = Vec::new();
    let mut reclipped = Vec::new();
    for entity in world.entities_with::<Motion>() {
        let origin = world
            .get::<Transform>(entity)
            .map_or(Transform::IDENTITY.origin, |t| t.origin);
        let anchor = CropAnchor::of(world, entity);
        let Some(motion) = world.get_mut::<Motion>(entity) else {
            continue;
        };
        let mut scripts = std::mem::take(&mut motion.scripts);
        scripts.retain_mut(|s| s.advance(&mut motion.lanes[s.lane], now));
        let scripted = !scripts.is_empty();
        motion.scripts = scripts;
        let values: [f32; LANES] = std::array::from_fn(|lane| motion.lanes[lane].sample(now).0);
        let mut moving = motion
            .lanes
            .iter_mut()
            .fold(scripted, |any, lane| lane.settle(now) | any);
        for prop in ColorProp::ALL {
            let Some(lanes) = &mut motion.colors[prop.index()] else {
                continue;
            };
            let color = color::from_lanes(lanes.map(|l| l.sample(now).0));
            let still = lanes.iter_mut().fold(false, |any, l| l.settle(now) | any);
            colors.push((entity, prop, color));
            if still {
                moving = true;
            } else {
                motion.colors[prop.index()] = None;
            }
        }
        if let Some(lanes) = &mut motion.corners {
            radii.push((entity, lanes.map(|l| l.sample(now).0.max(0.0))));
            if lanes.iter_mut().fold(false, |any, l| l.settle(now) | any) {
                moving = true;
            } else {
                motion.corners = None;
            }
        }
        let grow = [values[FLOW_W], values[FLOW_H]];
        if grow[0].abs() > 1.0e-3 || grow[1].abs() > 1.0e-3 {
            sized.push((entity, grow));
        }
        let was = std::mem::replace(&mut motion.active, moving);
        let exiting = motion.exiting;
        let targeted = motion.targeted;
        if moving {
            active += 1;
        } else if exiting {
            removed.push(entity);
        } else if was {
            settled.push(entity);
        }
        world.insert(entity, Opacity(values[OPACITY]));
        if targeted & (1 << BLUR) != 0 {
            world.insert(entity, Blur(values[BLUR].max(0.0)));
        }
        if targeted & (1 << BACKDROP) != 0 {
            world.insert(entity, BackdropBlur(values[BACKDROP].max(0.0)));
        }
        if targeted & (1 << PRESENCE) != 0 {
            if let Some(material) = world.get::<crate::Material>(entity).copied() {
                world.insert(entity, material.presence(values[PRESENCE]));
            }
        }
        if targeted & (1 << RADIUS) != 0 {
            world.insert(entity, crate::Radius(values[RADIUS].max(0.0)));
        }
        if targeted & (1 << ELEVATION) != 0 {
            world.insert(entity, crate::light::Elevation(values[ELEVATION].max(0.0)));
        }
        if targeted & (1 << DISSOLVE) != 0 {
            let amount = values[DISSOLVE].clamp(0.0, 1.0);
            if amount > 0.0 {
                world.insert(entity, crate::filter::Dissolve(amount));
            } else {
                world.remove::<crate::filter::Dissolve>(entity);
            }
        }
        if targeted & (1 << WIPE) != 0 {
            let amount = values[WIPE].clamp(0.0, 1.0);
            let wipe = world.get::<crate::filter::Wipe>(entity).copied();
            if amount > 0.0 || wipe.is_some() {
                let wipe = wipe.unwrap_or_else(|| {
                    crate::filter::Wipe::new(crate::filter::WipePattern::default(), 0.0)
                });
                world.insert(entity, crate::filter::Wipe { amount, ..wipe });
            }
        }
        if targeted & ((1 << ROTATE_X) | (1 << ROTATE_Y)) != 0 {
            let turn = world
                .get::<crate::Perspective>(entity)
                .copied()
                .unwrap_or(crate::Perspective::FLAT);
            world.insert(
                entity,
                crate::Perspective {
                    rotate_x: values[ROTATE_X],
                    rotate_y: values[ROTATE_Y],
                    ..turn
                },
            );
        }
        let transform = Transform {
            // An anchored crop shifts the presented frame inside the final
            // rect; the translation takes it back so the frame keeps its path.
            translate: [
                values[X] + values[FLOW_X] + values[FLOW_W] * anchor[0],
                values[Y] + values[FLOW_Y] + values[FLOW_H] * anchor[1],
            ],
            scale: [
                values[SCALE_X] * values[PRESS],
                values[SCALE_Y] * values[PRESS],
            ],
            rotate: values[ROTATE],
            origin,
        };
        let was_identity = world
            .get::<Transform>(entity)
            .is_none_or(|t| t.is_identity());
        if was_identity != transform.is_identity() {
            reclipped.push(entity);
        }
        world.insert(entity, transform);
    }
    for (entity, prop, color) in colors {
        match prop {
            ColorProp::Fill => world.insert(entity, color),
            ColorProp::Border => {
                if let Some(border) = world.get_mut::<Border>(entity) {
                    border.color = color;
                }
            }
            ColorProp::Text => {
                if let Some(label) = world.get_mut::<Label>(entity) {
                    label.color = Some(color);
                }
            }
        }
    }
    for (entity, radii) in radii {
        world.insert(entity, Corners(radii));
    }
    // Layout placed this frame's clips under the previous transform. A
    // group that starts or stops transforming clips differently below it.
    for entity in reclipped {
        crate::layout::reclip(world, entity);
    }
    for (entity, grow) in sized {
        present_size(world, entity, grow);
    }
    let scrolling = scroll::moving(world);
    let active = active + values::step(world, now);
    if let Some(clock) = world.resource_mut::<MotionClock>() {
        clock.active = active;
        clock.scrolling = scrolling;
    }
    for entity in settled {
        crate::event::send(
            world,
            MotionSettled {
                entity,
                removed: false,
            },
        );
    }
    for entity in removed {
        crate::hierarchy::despawn(world, entity);
        crate::event::send(
            world,
            MotionSettled {
                entity,
                removed: true,
            },
        );
    }
}

/// Put layout's own rects back before the frame's systems run, so input,
/// app code and layout never see a presented size.
pub(crate) fn restore(world: &mut World) {
    for entity in world.entities_with::<Motion>() {
        if let Some(rect) = world
            .get_mut::<Motion>(entity)
            .and_then(|m| m.resting.take())
        {
            world.insert(entity, rect);
        }
    }
}

// Draw `entity` at its layout size plus `grow`, top-left anchored, and clip
// it and its subtree to that size inside the parent's clip.
fn present_size(world: &mut World, entity: Entity, grow: [f32; 2]) {
    let Some(rect) = world.get::<Rect>(entity).copied() else {
        return;
    };
    let anchor = CropAnchor::of(world, entity);
    let presented = Rect {
        x: rect.x - grow[0] * anchor[0],
        y: rect.y - grow[1] * anchor[1],
        w: (rect.w + grow[0]).max(0.0),
        h: (rect.h + grow[1]).max(0.0),
    };
    let outer = world
        .get::<Parent>(entity)
        .and_then(|p| world.get::<Clip>(p.entity).copied())
        .unwrap_or_else(|| {
            let viewport = world
                .resource::<crate::Viewport>()
                .copied()
                .unwrap_or_default();
            Clip {
                x: 0.0,
                y: 0.0,
                w: viewport.width,
                h: viewport.height,
            }
        });
    let clip = outer.intersect(Clip::from_rect(presented));
    if let Some(motion) = world.get_mut::<Motion>(entity) {
        motion.resting = Some(rect);
    }
    world.insert(entity, presented);
    world.insert(entity, clip);
    let mut stack = crate::hierarchy::children_of(world, entity);
    while let Some(child) = stack.pop() {
        if let Some(own) = world.get::<Clip>(child).copied() {
            world.insert(child, own.intersect(clip));
        }
        stack.extend(crate::hierarchy::children_of(world, child));
    }
}

// Drive the press lane of every `PressScale` entity from the pointer.
fn press(world: &mut World, now: f64, reduced: bool) {
    let Some(pointer) = world.resource::<crate::Input>().map(|i| i.pointer) else {
        return;
    };
    for (entity, PressScale(factor)) in world
        .query::<PressScale>()
        .into_iter()
        .map(|(e, p)| (e, *p))
        .collect::<Vec<_>>()
    {
        let starts = pointer.pressed
            && pointer.button == crate::PointerButton::Left
            && pointer
                .press_at
                .and_then(|[x, y]| crate::layout::hit_test(world, x, y))
                .is_some_and(|hit| within(world, hit, entity));
        let was = world.get::<Motion>(entity).is_some_and(|m| m.pressed);
        if !starts && !was {
            continue;
        }
        let held = pointer.down;
        let [x, y] = pointer.position;
        let inside = world
            .get::<Rect>(entity)
            .is_some_and(|r| x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h);
        let target = if held && inside && factor.is_finite() {
            factor.max(0.0)
        } else {
            1.0
        };
        let Some(motion) = motion_mut(world, entity) else {
            continue;
        };
        motion.pressed = held;
        let lane = &mut motion.lanes[PRESS];
        if reduced {
            if lane.target != 1.0 || lane.sample(now).0 != 1.0 {
                lane.set(1.0);
                motion.active = true;
            }
        } else if lane.target != target {
            let spring = if target < 1.0 {
                Spring::new(0.15, 0.0)
            } else {
                Spring::new(0.4, 0.35)
            };
            lane.animate(now, target, Anim::new(Curve::Spring(spring)));
            motion.active = true;
        }
    }
}

fn within(world: &World, mut entity: Entity, ancestor: Entity) -> bool {
    loop {
        if entity == ancestor {
            return true;
        }
        match world.get::<Parent>(entity) {
            Some(parent) => entity = parent.entity,
            None => return false,
        }
    }
}

// Layout position inside the parent's content, ignoring the parent's scroll.
fn flow_position(world: &World, entity: Entity) -> Option<[f32; 2]> {
    if world.has::<crate::tabs::Hidden>(entity) {
        return None;
    }
    let rect = world.get::<Rect>(entity)?;
    let Some(parent) = world.get::<Parent>(entity).map(|p| p.entity) else {
        return Some([rect.x, rect.y]);
    };
    let origin = world.get::<Rect>(parent).map_or([0.0, 0.0], |r| [r.x, r.y]);
    let scroll = scroll::presented_offset(world, parent).unwrap_or([0.0, 0.0]);
    Some([
        rect.x - origin[0] - scroll[0],
        rect.y - origin[1] - scroll[1],
    ])
}
