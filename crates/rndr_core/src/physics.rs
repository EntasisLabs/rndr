//! Physics on top of motion: where a thrown thing comes to rest, and how it
//! gets there. See `docs/design/physics.md`.
//!
//! A [`Draggable`] entity follows the pointer from its layout position
//! (through [`Prop::X`] and [`Prop::Y`]), stretches past its bounds, and on
//! release coasts toward where its speed would carry it, landing on the
//! nearest snap point with a spring that starts at the release velocity.
//! Layout still owns where the entity rests; physics owns how far from that
//! it is drawn.
//!
//! ```
//! use rndr_core::physics::{self, DragAxis, Draggable};
//! use rndr_core::*;
//!
//! let mut sim = Sim::new();
//! let sheet = sim.world().spawn((
//!     Layout::column(),
//!     Draggable::new()
//!         .axis(DragAxis::Y)
//!         .bounds([0.0, 0.0], [0.0, 400.0])
//!         .snaps([[0.0, 0.0], [0.0, 200.0], [0.0, 400.0]]),
//! ));
//! sim.update();
//! physics::snap_to(sim.world(), sheet, 2);
//! assert_eq!(physics::snap_index(sim.world(), sheet), Some(2));
//! ```

use crate::access::{NumericAccess, NumericAccessSet};
use crate::entity::Entity;
use crate::event::Event;
use crate::hierarchy::Parent;
use crate::input::Input;
use crate::interaction::KeyNavigation;
use crate::keys::{KeyEvent, LogicalKey, NamedKey};
use crate::layout::{hit_test, Rect};
use crate::motion::{self, Anim, Prop, ScrollPhysics, Spring, VelocityTracker};
use crate::world::{Component, World};

/// How far something moves when dragged `over` points past an edge, for a
/// span `dim` points long (UIKit: `(1 − 1 / (|x|·0.55/d + 1)) · d`). Scroll
/// ports and [`Draggable`] bounds both stretch by this curve.
pub fn rubber_band(over: f32, dim: f32) -> f32 {
    if dim <= 0.0 {
        return 0.0;
    }
    let y = (1.0 - 1.0 / (over.abs() * 0.55 / dim + 1.0)) * dim;
    y.copysign(over)
}

/// Pointer travel, in points, before a press becomes a drag. Shorter presses
/// stay clicks for the entity's children.
pub const DRAG_SLOP: f32 = 4.0;

/// Where something at `position` moving at `velocity` units per second comes
/// to rest when it loses `1 - deceleration` of its speed every millisecond
/// (UIKit's rates, [`ScrollPhysics::NORMAL`] and [`ScrollPhysics::FAST`]),
/// following the same continuous decay as scroll flings and a [`Body`].
///
/// ```
/// use rndr_core::motion::ScrollPhysics;
/// use rndr_core::physics::project;
///
/// assert_eq!(project(10.0, 0.0, ScrollPhysics::NORMAL), 10.0);
/// // 1000 pt/s at the normal rate coasts about 500 points.
/// assert!((project(0.0, 1000.0, ScrollPhysics::NORMAL) - 499.5).abs() < 0.5);
/// ```
pub fn project(position: f32, velocity: f32, deceleration: f32) -> f32 {
    if !velocity.is_finite() || !deceleration.is_finite() {
        return position;
    }
    // Continuous decay at `rate` per millisecond, the curve scroll flings
    // and coasting bodies follow: v(t) = v0·e^(−kt), k = −ln(rate)·1000.
    let k = -deceleration.clamp(0.5, 0.99999).ln() * 1000.0;
    position + velocity / k
}

/// Which axes a [`Draggable`] moves on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DragAxis {
    /// Horizontal only.
    X,
    /// Vertical only.
    Y,
    /// Both.
    #[default]
    Both,
}

impl DragAxis {
    fn mask(self) -> [bool; 2] {
        match self {
            Self::X => [true, false],
            Self::Y => [false, true],
            Self::Both => [true, true],
        }
    }
}

/// An entity you can pick up, throw and land on a snap point.
///
/// Offsets are in points from the entity's layout position. Without snap
/// points a throw comes to rest where its speed carries it, inside the
/// bounds. With them it lands on the one nearest that point.
#[derive(Clone, Debug, PartialEq)]
pub struct Draggable {
    /// Axes the drag moves on.
    pub axis: DragAxis,
    /// Lowest and highest offset on each axis. `None` is unbounded.
    pub bounds: Option<([f32; 2], [f32; 2])>,
    /// Resting offsets. Order matters for the keyboard and the published value.
    pub snaps: Vec<[f32; 2]>,
    /// Height added while held, through [`Prop::Elevation`]. Zero leaves the
    /// height alone.
    pub lift: f32,
    /// Spring that lands the throw.
    pub spring: Spring,
    /// Fraction of speed kept per millisecond while coasting.
    pub deceleration: f32,
    /// Past the bounds, a drag stretches instead of stopping.
    pub rubber_band: bool,
    /// Only a press inside this entity (and its children) starts a drag, or
    /// one in scrolling content shared through [`Self::scroll_handoff`].
    pub handle: Option<Entity>,
    /// Share drags with a scroll port inside the entity, like a sheet with
    /// scrolling content. Pulling content back toward its start scrolls it
    /// first, and once it is at its start the drag moves the entity, even
    /// mid-gesture. Pushing the other way moves the entity until it reaches
    /// its bounds; after that, a new drag scrolls the content.
    pub scroll_handoff: bool,
}

impl Default for Draggable {
    fn default() -> Self {
        Self {
            axis: DragAxis::Both,
            bounds: None,
            snaps: Vec::new(),
            lift: 0.0,
            spring: Spring::new(0.45, 0.1),
            deceleration: ScrollPhysics::NORMAL,
            rubber_band: true,
            handle: None,
            scroll_handoff: false,
        }
    }
}

impl Draggable {
    /// Both axes, unbounded, no snap points.
    pub fn new() -> Self {
        Self::default()
    }

    /// Move on `axis` only.
    pub fn axis(mut self, axis: DragAxis) -> Self {
        self.axis = axis;
        self
    }

    /// Keep the offset between `min` and `max` on each axis.
    pub fn bounds(mut self, min: [f32; 2], max: [f32; 2]) -> Self {
        self.bounds = Some((min, max));
        self
    }

    /// Rest on one of these offsets.
    pub fn snaps(mut self, snaps: impl IntoIterator<Item = [f32; 2]>) -> Self {
        self.snaps = snaps.into_iter().collect();
        self
    }

    /// Rise `points` while held.
    pub fn lift(mut self, points: f32) -> Self {
        self.lift = points;
        self
    }

    /// Land with `spring`.
    pub fn spring(mut self, spring: Spring) -> Self {
        self.spring = spring;
        self
    }

    /// Coast with this deceleration rate.
    pub fn deceleration(mut self, rate: f32) -> Self {
        self.deceleration = rate;
        self
    }

    /// Stop hard at the bounds instead of stretching past them.
    pub fn rigid(mut self) -> Self {
        self.rubber_band = false;
        self
    }

    /// Share drags with scrolling content inside; see [`Self::scroll_handoff`].
    pub fn scroll_handoff(mut self) -> Self {
        self.scroll_handoff = true;
        self
    }

    /// Start drags only from `handle`, such as a sheet's grabber.
    pub fn handle(mut self, handle: Entity) -> Self {
        self.handle = Some(handle);
        self
    }

    fn clamp(&self, offset: [f32; 2]) -> [f32; 2] {
        let Some((min, max)) = self.bounds else {
            return offset;
        };
        [0, 1].map(|a| offset[a].clamp(min[a].min(max[a]), max[a].max(min[a])))
    }

    /// Where a release at `offset` moving at `velocity` lands, and the snap
    /// point it lands on.
    pub fn landing(&self, offset: [f32; 2], velocity: [f32; 2]) -> ([f32; 2], Option<usize>) {
        let mask = self.axis.mask();
        let projected = self.clamp([0, 1].map(|a| {
            if mask[a] {
                project(offset[a], velocity[a], self.deceleration)
            } else {
                offset[a]
            }
        }));
        let distance = |p: [f32; 2]| {
            (0..2)
                .filter(|&a| mask[a])
                .map(|a| (p[a] - projected[a]).powi(2))
                .sum::<f32>()
        };
        match self
            .snaps
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| distance(**a).total_cmp(&distance(**b)))
        {
            Some((i, &snap)) => (snap, Some(i)),
            None => (projected, None),
        }
    }
}

impl Component for Draggable {}

/// A drag passed [`DRAG_SLOP`] and is following the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DragStarted {
    /// The dragged entity.
    pub entity: Entity,
}
impl Event for DragStarted {}

/// The pointer let go of a drag.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DragReleased {
    /// The dragged entity.
    pub entity: Entity,
    /// Release velocity in points per second.
    pub velocity: [f32; 2],
    /// Offset it is landing on.
    pub target: [f32; 2],
    /// Snap point it is landing on.
    pub snap: Option<usize>,
}
impl Event for DragReleased {}

/// A throw or [`snap_to`] came to rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DragSettled {
    /// The entity that came to rest.
    pub entity: Entity,
    /// Snap point it rests on.
    pub snap: Option<usize>,
}
impl Event for DragSettled {}

/// Resting state of one draggable.
#[derive(Clone, Copy, Debug, Default)]
struct DragState {
    snap: Option<usize>,
    settling: bool,
    /// Height before the lift, restored on release.
    rest_height: Option<f32>,
}
impl Component for DragState {}

/// The press being tracked.
#[derive(Clone, Debug)]
struct Grab {
    entity: Entity,
    origin: [f32; 2],
    start: [f32; 2],
    active: bool,
    tracker: VelocityTracker,
    /// Scroll port the press landed in, when the drag shares with it.
    port: Option<Entity>,
    /// The scroll port has the gesture for now.
    yielded: bool,
    /// Pointer position last frame.
    last: [f32; 2],
}

#[derive(Clone, Debug, Default)]
struct Grabs(Option<Grab>);

/// Snap point `entity` rests on or is landing on.
pub fn snap_index(world: &World, entity: Entity) -> Option<usize> {
    world.get::<DragState>(entity).and_then(|s| s.snap)
}

/// A drag is following the pointer.
pub fn is_dragging(world: &World, entity: Entity) -> bool {
    world
        .resource::<Grabs>()
        .and_then(|g| g.0.as_ref())
        .is_some_and(|g| g.entity == entity && g.active)
}

/// Move `entity` to its snap point `index` with its spring, as a release
/// would. Returns false when there is no such snap point.
pub fn snap_to(world: &mut World, entity: Entity, index: usize) -> bool {
    let Some(snap) = world
        .get::<Draggable>(entity)
        .and_then(|d| d.snaps.get(index).copied())
    else {
        return false;
    };
    land(world, entity, snap, Some(index), [0.0; 2]);
    true
}

fn offset(world: &World, entity: Entity) -> [f32; 2] {
    [Prop::X, Prop::Y].map(|p| motion::value(world, entity, p).unwrap_or(0.0))
}

fn land(world: &mut World, entity: Entity, target: [f32; 2], snap: Option<usize>, v: [f32; 2]) {
    let Some(drag) = world.get::<Draggable>(entity).cloned() else {
        return;
    };
    let mask = drag.axis.mask();
    for (a, prop) in [Prop::X, Prop::Y].into_iter().enumerate() {
        if mask[a] {
            let anim = Anim::new(drag.spring.into()).velocity(v[a]);
            motion::animate(world, entity, prop, target[a], anim);
        }
    }
    let state = world.get::<DragState>(entity).copied().unwrap_or_default();
    world.insert(
        entity,
        DragState {
            snap,
            settling: true,
            ..state
        },
    );
    publish(world, entity);
}

fn lift(world: &mut World, entity: Entity, up: bool) {
    let Some(lift) = world
        .get::<Draggable>(entity)
        .map(|d| d.lift)
        .filter(|l| l.is_finite() && *l != 0.0)
    else {
        return;
    };
    let mut state = world.get::<DragState>(entity).copied().unwrap_or_default();
    let anim = Anim::new(motion::Curve::tween(0.18, motion::Easing::EaseOut));
    if up {
        let rest = world
            .get::<crate::light::Elevation>(entity)
            .map_or(0.0, |e| e.points());
        state.rest_height.get_or_insert(rest);
        let rest = state.rest_height.unwrap_or(rest);
        motion::animate(world, entity, Prop::Elevation, rest + lift, anim);
    } else if let Some(rest) = state.rest_height.take() {
        motion::animate(world, entity, Prop::Elevation, rest, anim);
    }
    world.insert(entity, state);
}

/// The draggable a press on `hit` grabs, honouring handles.
fn grabbed(world: &World, hit: Entity) -> Option<Entity> {
    let mut chain = vec![hit];
    let mut at = hit;
    while let Some(parent) = world.get::<Parent>(at).map(|p| p.entity) {
        chain.push(parent);
        at = parent;
    }
    chain.iter().copied().enumerate().find_map(|(i, e)| {
        let d = world.get::<Draggable>(e)?;
        // A handle limits drags to itself, and to scrolling content the
        // draggable shares drags with.
        let shared = d.scroll_handoff
            && chain[..i]
                .iter()
                .any(|x| world.has::<crate::layout::Scroll>(*x));
        match d.handle {
            Some(handle) => (chain.contains(&handle) || shared).then_some(e),
            None => Some(e),
        }
    })
}

/// A press on `hit` belongs to a draggable, so scrolling leaves it alone.
pub(crate) fn claims(world: &World, hit: Entity) -> bool {
    grabbed(world, hit).is_some_and(|e| shared_port(world, hit, e).is_none())
}

/// Scroll port between `hit` and draggable `entity`, when they share drags.
fn shared_port(world: &World, hit: Entity, entity: Entity) -> Option<Entity> {
    if !world
        .get::<Draggable>(entity)
        .is_some_and(|d| d.scroll_handoff)
    {
        return None;
    }
    let mut at = Some(hit);
    while let Some(e) = at.filter(|e| *e != entity) {
        if world.has::<crate::layout::Scroll>(e) {
            return Some(e);
        }
        at = world.get::<Parent>(e).map(|p| p.entity);
    }
    None
}

/// The port's offset is at its start on axis `a`.
fn at_start(world: &World, port: Entity, a: usize) -> bool {
    world
        .get::<crate::layout::Scroll>(port)
        .is_none_or(|s| s.offset[a] >= -0.5)
}

/// The draggable can still move by `d` on axis `a` inside its bounds.
fn can_move(drag: &Draggable, at: [f32; 2], a: usize, d: f32) -> bool {
    match drag.bounds {
        None => true,
        Some((min, max)) => {
            let (lo, hi) = (min[a].min(max[a]), max[a].max(min[a]));
            if d > 0.0 {
                at[a] < hi - 0.5
            } else {
                at[a] > lo + 0.5
            }
        }
    }
}

/// Whether a draggable sharing drags with scroll `port` takes this
/// movement instead of the port. `first` is the movement that crossed the
/// slop; later calls pass one frame's movement. Scroll asks before it moves,
/// so the answer holds whichever system runs first.
pub(crate) fn takes_from(world: &World, port: Entity, delta: [f32; 2], first: bool) -> bool {
    let Some(grab) = world
        .resource::<Grabs>()
        .and_then(|g| g.0.as_ref())
        .filter(|g| g.port == Some(port))
    else {
        return false;
    };
    if grab.active {
        return true;
    }
    let Some(drag) = world.get::<Draggable>(grab.entity) else {
        return false;
    };
    let mask = drag.axis.mask();
    let a = if mask[0] && (!mask[1] || delta[0].abs() > delta[1].abs()) {
        0
    } else {
        1
    };
    let d = delta[a];
    let at = offset(world, grab.entity);
    if first {
        can_move(drag, at, a, d) && (d <= 0.0 || at_start(world, port, a))
    } else {
        d > 0.0 && at_start(world, port, a) && can_move(drag, at, a, d)
    }
}

/// Stop the scroll port's drag so the draggable takes the gesture.
fn take_from_scroll(world: &mut World) {
    if let Some(drag) = world.resource_mut::<crate::layout::ScrollDrag>() {
        drag.entity = None;
    }
}

/// Publish the snap point as a value assistive technology can read and set.
fn publish(world: &mut World, entity: Entity) {
    let Some(drag) = world.get::<Draggable>(entity) else {
        return;
    };
    if drag.snaps.len() < 2 {
        return;
    }
    let max = (drag.snaps.len() - 1) as f64;
    let horizontal = drag.axis == DragAxis::X;
    let value = snap_index(world, entity).unwrap_or(0) as f64;
    world.insert(
        entity,
        NumericAccess {
            value,
            min: 0.0,
            max,
            step: 1.0,
            jump: 1.0,
            horizontal,
        },
    );
}

/// Arrow keys step between snap points; Home and End go to the ends.
fn key(world: &mut World, entity: Entity, event: &KeyEvent) -> bool {
    if event.released {
        return false;
    }
    let Some(count) = world.get::<Draggable>(entity).map(|d| d.snaps.len()) else {
        return false;
    };
    if count == 0 {
        return false;
    }
    let at = snap_index(world, entity).unwrap_or(0);
    let next = match event.logical {
        LogicalKey::Named(NamedKey::ArrowUp | NamedKey::ArrowLeft) => at.saturating_sub(1),
        LogicalKey::Named(NamedKey::ArrowDown | NamedKey::ArrowRight) => (at + 1).min(count - 1),
        LogicalKey::Named(NamedKey::Home) => 0,
        LogicalKey::Named(NamedKey::End) => count - 1,
        _ => return false,
    };
    snap_to(world, entity, next);
    true
}

/// Follow, release and settle draggables. Runs after the input systems, so
/// Update sees this frame's drag events.
pub(crate) fn drive(world: &mut World) {
    for entity in world.entities_with::<Draggable>() {
        if !world.has::<DragState>(entity) {
            world.insert(entity, DragState::default());
            publish(world, entity);
        }
        if world.has::<crate::Focusable>(entity) && !world.has::<KeyNavigation>(entity) {
            world.insert(entity, KeyNavigation(key));
        }
    }
    let requests: Vec<NumericAccessSet> = crate::event::events::<NumericAccessSet>(world).to_vec();
    for request in requests {
        if world.has::<Draggable>(request.entity) && request.value.is_finite() {
            snap_to(
                world,
                request.entity,
                request.value.round().max(0.0) as usize,
            );
        }
    }
    settle(world);
    let now = motion::clock_seconds(world);
    follow(world, now);
    simulate(world, now);
}

/// Track the press on a draggable: catch, follow, release.
fn follow(world: &mut World, now: f64) {
    let Some(pointer) = world.resource::<Input>().map(|i| i.pointer) else {
        return;
    };
    let mut grab = world.resource_mut::<Grabs>().and_then(|g| g.0.take());
    if pointer.pressed && grab.is_none() {
        let hit = hit_test(world, pointer.position[0], pointer.position[1]);
        if let Some((hit, entity)) = hit.and_then(|hit| grabbed(world, hit).map(|e| (hit, e))) {
            let port = shared_port(world, hit, entity);
            // Catch a throw or a coast where it is drawn.
            world.remove::<Coast>(entity);
            world.remove::<Stepped>(entity);
            let start = offset(world, entity);
            for (a, prop) in [Prop::X, Prop::Y].into_iter().enumerate() {
                if world.has::<motion::Motion>(entity) {
                    motion::set(world, entity, prop, start[a]);
                }
            }
            let mut tracker = VelocityTracker::new();
            tracker.record_secs(now, start);
            grab = Some(Grab {
                entity,
                origin: pointer.position,
                start,
                active: false,
                tracker,
                port,
                yielded: false,
                last: pointer.position,
            });
        }
    }
    let Some(mut g) = grab else {
        return;
    };
    let Some(drag) = world.get::<Draggable>(g.entity).cloned() else {
        return;
    };
    let mask = drag.axis.mask();
    let moved = [0, 1].map(|a| {
        if mask[a] {
            pointer.position[a] - g.origin[a]
        } else {
            0.0
        }
    });
    if pointer.down {
        // The axis the gesture runs along and which way it moved this frame.
        let a = if mask[0] && (!mask[1] || moved[0].abs() > moved[1].abs()) {
            0
        } else {
            1
        };
        let step = pointer.position[a] - g.last[a];
        g.last = pointer.position;
        if let Some(port) = g.port.filter(|_| !g.active) {
            let at = offset(world, g.entity);
            if !g.yielded && moved[0].hypot(moved[1]) >= DRAG_SLOP {
                // First movement: pulling content back toward its start
                // scrolls it first; pushing moves the draggable first.
                let d = moved[a];
                let pulling = d > 0.0;
                let takes = can_move(&drag, at, a, d) && (!pulling || at_start(world, port, a));
                if takes {
                    take_from_scroll(world);
                } else {
                    g.yielded = true;
                }
            } else if g.yielded
                && step > 0.0
                && at_start(world, port, a)
                && can_move(&drag, at, a, step)
            {
                // The content reached its start while pulled: the draggable
                // takes over from here.
                take_from_scroll(world);
                g.yielded = false;
                g.origin = pointer.position;
                g.start = at;
                g.active = true;
                g.tracker.reset();
                g.tracker.record_secs(now, at);
                lift(world, g.entity, true);
                crate::event::send(world, DragStarted { entity: g.entity });
                world.insert_resource(Grabs(Some(g)));
                return;
            }
            if g.yielded {
                world.insert_resource(Grabs(Some(g)));
                return;
            }
        }
        if !g.active && moved[0].hypot(moved[1]) >= DRAG_SLOP {
            g.active = true;
            lift(world, g.entity, true);
            crate::event::send(world, DragStarted { entity: g.entity });
        }
        if g.active {
            let raw = [g.start[0] + moved[0], g.start[1] + moved[1]];
            g.tracker.record_secs(now, raw);
            let shown = stretch(world, g.entity, &drag, raw);
            for (a, prop) in [Prop::X, Prop::Y].into_iter().enumerate() {
                if mask[a] {
                    motion::set(world, g.entity, prop, shown[a]);
                }
            }
        }
        world.insert_resource(Grabs(Some(g)));
        return;
    }
    if g.yielded {
        // The content had the gesture; the draggable stays where it is.
        world.insert_resource(Grabs(None));
        return;
    }
    // Released: land where the throw carries it, or back on a snap point
    // after a click that caught it mid-flight.
    let at = offset(world, g.entity);
    let velocity = if g.active {
        let v = g.tracker.velocity();
        [0, 1].map(|a| if mask[a] { v[a] } else { 0.0 })
    } else {
        [0.0; 2]
    };
    let (target, snap) = drag.landing(at, velocity);
    if g.active && drag.snaps.is_empty() && world.has::<Body>(g.entity) {
        // A body keeps the throw: it coasts and meets its walls.
        start_coast(world, g.entity, at, velocity, now);
    } else if g.active || at != target {
        land(world, g.entity, target, snap, velocity);
    }
    if g.active {
        lift(world, g.entity, false);
        crate::event::send(
            world,
            DragReleased {
                entity: g.entity,
                velocity,
                target,
                snap,
            },
        );
    }
    world.insert_resource(Grabs(None));
}

/// Offset shown for a raw drag offset: past the bounds it stretches.
fn stretch(world: &World, entity: Entity, drag: &Draggable, raw: [f32; 2]) -> [f32; 2] {
    let Some((min, max)) = drag.bounds else {
        return raw;
    };
    let size = world
        .get::<Rect>(entity)
        .map_or([400.0; 2], |r| [r.w.max(1.0), r.h.max(1.0)]);
    [0, 1].map(|a| {
        let (lo, hi) = (min[a].min(max[a]), max[a].max(min[a]));
        let edge = raw[a].clamp(lo, hi);
        if !drag.rubber_band {
            edge
        } else {
            edge + rubber_band(raw[a] - edge, size[a])
        }
    })
}

/// Report draggables whose landing has come to rest.
fn settle(world: &mut World) {
    for entity in world.entities_with::<DragState>() {
        let Some(state) = world.get::<DragState>(entity).copied() else {
            continue;
        };
        if !state.settling || is_dragging(world, entity) {
            continue;
        }
        if motion::props_moving(world, entity, &[Prop::X, Prop::Y]) {
            continue;
        }
        world.insert(
            entity,
            DragState {
                settling: false,
                ..state
            },
        );
        crate::event::send(
            world,
            DragSettled {
                entity,
                snap: state.snap,
            },
        );
    }
}

/// What a [`Body`] does at its bounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Walls {
    /// Reflect, keeping this fraction of the speed (0 stops dead, 1 is
    /// perfectly elastic).
    Bounce(f32),
    /// Run past the wall and spring back to it, like an overscrolled list.
    Spring(Spring),
    /// Stop at the wall.
    Stop,
}

/// An entity that keeps moving after a throw or an [`impulse`], slowing
/// with friction, until it comes to rest.
///
/// It moves its offset from layout position (through [`Prop::X`] and
/// [`Prop::Y`]) along an exact exponential decay, the curve scroll flings
/// use, so a coast with no walls ends where [`project`] says. With `bounds`
/// it meets walls on each axis, and [`Walls`] decides what happens there.
/// Paired with a [`Draggable`] that has no snap points, a release starts a
/// coast instead of a landing. Under reduced motion a body doesn't coast.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Body {
    /// Lowest and highest offset on each axis. `None` is unbounded.
    pub bounds: Option<([f32; 2], [f32; 2])>,
    /// Fraction of speed kept per millisecond.
    pub deceleration: f32,
    /// What happens at the bounds.
    pub walls: Walls,
}

impl Default for Body {
    fn default() -> Self {
        Self {
            bounds: None,
            deceleration: ScrollPhysics::NORMAL,
            walls: Walls::Bounce(0.6),
        }
    }
}

impl Body {
    /// Unbounded, normal friction, bouncing at 60% if given bounds.
    pub fn new() -> Self {
        Self::default()
    }

    /// Keep the offset between `min` and `max` on each axis.
    pub fn bounds(mut self, min: [f32; 2], max: [f32; 2]) -> Self {
        self.bounds = Some((min, max));
        self
    }

    /// Friction as the fraction of speed kept per millisecond.
    pub fn deceleration(mut self, rate: f32) -> Self {
        self.deceleration = rate;
        self
    }

    /// What happens at the bounds.
    pub fn walls(mut self, walls: Walls) -> Self {
        self.walls = walls;
        self
    }

    /// Decay constant per second.
    fn k(self) -> f64 {
        let rate = if self.deceleration.is_finite() {
            self.deceleration.clamp(0.5, 0.99999)
        } else {
            ScrollPhysics::NORMAL
        };
        -f64::from(rate).ln() * 1000.0
    }
}

impl Component for Body {}

/// A coasting body hit a wall.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyHit {
    /// The body.
    pub entity: Entity,
    /// 0 for a left or right wall, 1 for top or bottom.
    pub axis: usize,
    /// Speed into the wall, in points per second.
    pub speed: f32,
}
impl Event for BodyHit {}

/// A coasting body came to rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodySettled {
    /// The body.
    pub entity: Entity,
    /// Where it rests, as an offset from its layout position.
    pub offset: [f32; 2],
}
impl Event for BodySettled {}

/// Remaining travel, in points, below which a coast ends.
const REST: f64 = 0.05;
/// Slower than this into a wall, in points per second, a bounce stops.
const MIN_BOUNCE: f64 = 8.0;

/// One axis of a coast: an exponential decay from `x0` at `v0`, from `t0`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Segment {
    t0: f64,
    x0: f64,
    v0: f64,
}

impl Segment {
    fn at(self, k: f64, now: f64) -> (f64, f64) {
        let t = (now - self.t0).max(0.0);
        let e = (-k * t).exp();
        (self.x0 + self.v0 / k * (1.0 - e), self.v0 * e)
    }

    /// When and how fast it reaches `wall`, if it does.
    fn hit(self, k: f64, wall: f64) -> Option<(f64, f64)> {
        if self.v0 == 0.0 {
            return None;
        }
        let u = 1.0 - (wall - self.x0) * k / self.v0;
        (u > 0.0 && u < 1.0 + 1e-12).then(|| (self.t0 - u.min(1.0).ln() / k, self.v0 * u))
    }
}

/// A coast handed off to a spring at a wall; settled when the spring is.
#[derive(Clone, Copy, Debug, Default)]
struct SpringingBack;
impl Component for SpringingBack {}

/// A coast in progress, one segment per axis still moving.
#[derive(Clone, Copy, Debug, Default)]
struct Coast {
    axes: [Option<Segment>; 2],
}
impl Component for Coast {}

/// Kick `entity` with `velocity` points per second, added to any coast it
/// is already on. The entity needs a [`Body`].
pub fn impulse(world: &mut World, entity: Entity, velocity: [f32; 2]) -> bool {
    if !world.has::<Body>(entity) {
        return false;
    }
    let now = motion::clock_seconds(world);
    let current = body_velocity(world, entity);
    let at = offset(world, entity);
    start_coast(
        world,
        entity,
        at,
        [velocity[0] + current[0], velocity[1] + current[1]],
        now,
    );
    true
}

/// Velocity of a coasting body, in points per second. Zero at rest.
pub fn body_velocity(world: &World, entity: Entity) -> [f32; 2] {
    if let Some(stepped) = world.get::<Stepped>(entity) {
        return stepped.v.map(|v| v as f32);
    }
    let (Some(coast), Some(body)) = (world.get::<Coast>(entity), world.get::<Body>(entity)) else {
        return [0.0; 2];
    };
    let now = motion::clock_seconds_now(world);
    let k = body.k();
    [0, 1].map(|a| coast.axes[a].map_or(0.0, |s| s.at(k, now).1 as f32))
}

/// A body is coasting.
pub fn is_coasting(world: &World, entity: Entity) -> bool {
    world.has::<Coast>(entity) || world.has::<Stepped>(entity)
}

/// Stop a coast where the body is now.
pub fn stop(world: &mut World, entity: Entity) {
    world.remove::<Coast>(entity);
    world.remove::<Stepped>(entity);
    world.remove::<SpringingBack>(entity);
}

/// Some body is coasting, so frames must keep coming.
pub(crate) fn any_coasting(world: &World) -> bool {
    !world.entities_with::<Coast>().is_empty() || !world.entities_with::<Stepped>().is_empty()
}

fn start_coast(world: &mut World, entity: Entity, at: [f32; 2], velocity: [f32; 2], now: f64) {
    if motion::reduced_motion(world) {
        world.remove::<Coast>(entity);
        world.remove::<Stepped>(entity);
        return;
    }
    if forced(world, entity) {
        // Forces need stepping; the exact coast covers force-free bodies.
        world.remove::<Coast>(entity);
        let v = [0, 1].map(|a| {
            let v = f64::from(velocity[a]);
            if v.is_finite() {
                v
            } else {
                0.0
            }
        });
        world.insert(
            entity,
            Stepped {
                x: at.map(f64::from),
                v,
                t: now,
            },
        );
        for (a, prop) in [Prop::X, Prop::Y].into_iter().enumerate() {
            motion::set(world, entity, prop, at[a]);
        }
        return;
    }
    let mask = world
        .get::<Draggable>(entity)
        .map_or([true; 2], |d| d.axis.mask());
    let mut coast = Coast::default();
    for a in 0..2 {
        if mask[a] && velocity[a].is_finite() && velocity[a] != 0.0 {
            coast.axes[a] = Some(Segment {
                t0: now,
                x0: f64::from(at[a]),
                v0: f64::from(velocity[a]),
            });
        }
    }
    if coast.axes.iter().any(Option::is_some) {
        world.insert(entity, coast);
    } else {
        world.remove::<Coast>(entity);
    }
    // A coast owns the offset: stop any landing still under way.
    for (a, prop) in [Prop::X, Prop::Y].into_iter().enumerate() {
        if coast.axes[a].is_some() {
            motion::set(world, entity, prop, at[a]);
        }
    }
}

/// Advance every coast to `now`: decay, meet walls, come to rest.
fn coast(world: &mut World, now: f64) {
    for entity in world.entities_with::<Coast>() {
        let (Some(mut coast), Some(body)) = (
            world.get::<Coast>(entity).copied(),
            world.get::<Body>(entity).copied(),
        ) else {
            world.remove::<Coast>(entity);
            continue;
        };
        let k = body.k();
        let mut hits = Vec::new();
        let mut springs = Vec::new();
        for a in 0..2 {
            let Some(mut seg) = coast.axes[a] else {
                continue;
            };
            let walls = body
                .bounds
                .map(|(min, max)| (f64::from(min[a].min(max[a])), f64::from(max[a].max(min[a]))));
            // Starting outside the walls: spring straight back in.
            if let Some((lo, hi)) = walls.filter(|(lo, hi)| seg.x0 < *lo || seg.x0 > *hi) {
                let wall = seg.x0.clamp(lo, hi);
                springs.push((a, wall as f32, seg.v0 as f32));
                coast.axes[a] = None;
                continue;
            }
            // Meet each wall the decay reaches before now.
            let mut moving = true;
            for _ in 0..16 {
                let Some((lo, hi)) = walls else { break };
                let wall = if seg.v0 > 0.0 { hi } else { lo };
                let Some((t_hit, v_hit)) = seg.hit(k, wall).filter(|(t, _)| *t <= now) else {
                    break;
                };
                hits.push(BodyHit {
                    entity,
                    axis: a,
                    speed: v_hit.abs() as f32,
                });
                match body.walls {
                    Walls::Bounce(e) => {
                        let v = -v_hit * f64::from(e.clamp(0.0, 1.0));
                        if v.abs() < MIN_BOUNCE {
                            seg = Segment {
                                t0: t_hit,
                                x0: wall,
                                v0: 0.0,
                            };
                            moving = false;
                            break;
                        }
                        seg = Segment {
                            t0: t_hit,
                            x0: wall,
                            v0: v,
                        };
                    }
                    Walls::Stop => {
                        seg = Segment {
                            t0: t_hit,
                            x0: wall,
                            v0: 0.0,
                        };
                        moving = false;
                        break;
                    }
                    Walls::Spring(_) => {
                        springs.push((a, wall as f32, v_hit as f32));
                        moving = false;
                        seg.v0 = 0.0;
                        break;
                    }
                }
            }
            let (x, v) = seg.at(k, now);
            if springs.iter().any(|(axis, ..)| *axis == a) {
                coast.axes[a] = None;
                continue;
            }
            motion::set(world, entity, [Prop::X, Prop::Y][a], x as f32);
            coast.axes[a] = (moving && (v / k).abs() > REST).then_some(seg);
            if coast.axes[a].is_none() {
                // Land exactly on the rest point.
                let rest = (seg.x0 + seg.v0 / k) as f32;
                motion::set(world, entity, [Prop::X, Prop::Y][a], rest);
            }
        }
        let sprang = !springs.is_empty();
        for (a, wall, v) in springs {
            if let Walls::Spring(spring) = body.walls {
                let anim = Anim::new(spring.into()).velocity(v);
                motion::animate(world, entity, [Prop::X, Prop::Y][a], wall, anim);
            } else {
                let anim = Anim::new(Spring::new(0.45, 0.0).into()).velocity(v);
                motion::animate(world, entity, [Prop::X, Prop::Y][a], wall, anim);
            }
        }
        for hit in hits {
            crate::event::send(world, hit);
        }
        if sprang {
            world.insert(entity, SpringingBack);
        }
        if coast.axes.iter().any(Option::is_some) {
            world.insert(entity, coast);
        } else {
            world.remove::<Coast>(entity);
            if !world.has::<SpringingBack>(entity) {
                let at = offset(world, entity);
                crate::event::send(world, BodySettled { entity, offset: at });
            }
        }
    }
}

/// Report bodies whose spring back from a wall has come to rest.
fn sprung(world: &mut World) {
    for entity in world.entities_with::<SpringingBack>() {
        if world.has::<Coast>(entity) || motion::props_moving(world, entity, &[Prop::X, Prop::Y]) {
            continue;
        }
        world.remove::<SpringingBack>(entity);
        let at = offset(world, entity);
        crate::event::send(world, BodySettled { entity, offset: at });
    }
}

/// Constant acceleration on a [`Body`], in points per second squared, such
/// as `[0.0, 2000.0]` for falling down the screen.
///
/// A body under a force is stepped in sub-steps of at most 4 ms instead of
/// following the exact coast, wakes when it is free to move (gravity with
/// nothing below it), and settles once it is slow and supported by a wall.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gravity(
    /// Acceleration on each axis.
    pub [f32; 2],
);

impl Gravity {
    /// Down the screen at `strength` points per second squared.
    pub const fn down(strength: f32) -> Self {
        Self([0.0, strength])
    }
}

impl Component for Gravity {}

/// What a [`Tether`] holds on to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Anchor {
    /// A fixed offset from the body's layout position.
    Point([f32; 2]),
    /// Another entity's drawn centre.
    Entity(Entity),
}

/// A spring from a [`Body`] to an [`Anchor`], such as a card dangling from
/// a pin or a puck on a string. It pulls the body's centre toward
/// `length` points from the anchor with `spring`'s stiffness and damping;
/// a rope only pulls when stretched. Moving the anchor (say, dragging the
/// entity it holds) wakes the body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tether {
    /// What it holds on to.
    pub anchor: Anchor,
    /// Rest length in points.
    pub length: f32,
    /// Stiffness and damping, as a motion spring's duration and bounce.
    pub spring: Spring,
    /// Only pull when longer than `length`, like a string.
    pub rope: bool,
}

impl Tether {
    /// A springy tether `length` points long.
    pub fn new(anchor: Anchor, length: f32) -> Self {
        Self {
            anchor,
            length,
            spring: Spring::new(0.6, 0.3),
            rope: false,
        }
    }

    /// Stiffness and damping.
    pub fn spring(mut self, spring: Spring) -> Self {
        self.spring = spring;
        self
    }

    /// Only pull when stretched.
    pub fn rope(mut self) -> Self {
        self.rope = true;
        self
    }
}

impl Component for Tether {}

/// A body moving under forces, stepped from `t`.
#[derive(Clone, Copy, Debug)]
struct Stepped {
    x: [f64; 2],
    v: [f64; 2],
    t: f64,
}
impl Component for Stepped {}

/// Slower than this, in points per second, a supported body rests.
const REST_SPEED: f64 = 4.0;
/// Net acceleration below which a body is held, in points per second squared.
const REST_FORCE: f64 = 6.0;

fn forced(world: &World, entity: Entity) -> bool {
    world.has::<Body>(entity) && (world.has::<Gravity>(entity) || world.has::<Tether>(entity))
}

/// Centre of `entity` as drawn, in screen points.
fn drawn_centre(world: &World, entity: Entity) -> Option<[f64; 2]> {
    let r = world.get::<Rect>(entity)?;
    let at = offset(world, entity);
    Some([
        f64::from(r.x + r.w * 0.5 + at[0]),
        f64::from(r.y + r.h * 0.5 + at[1]),
    ])
}

/// Acceleration on `entity` at offset `x` moving at `v`, before walls.
fn acceleration(world: &World, entity: Entity, x: [f64; 2], v: [f64; 2]) -> [f64; 2] {
    let mut a = world
        .get::<Gravity>(entity)
        .map_or([0.0; 2], |g| g.0.map(f64::from));
    if let (Some(tether), Some(rect)) = (world.get::<Tether>(entity), world.get::<Rect>(entity)) {
        let home = [
            f64::from(rect.x + rect.w * 0.5),
            f64::from(rect.y + rect.h * 0.5),
        ];
        let anchor = match tether.anchor {
            Anchor::Point(p) => Some([f64::from(p[0]), f64::from(p[1])]),
            Anchor::Entity(e) => drawn_centre(world, e).map(|c| [c[0] - home[0], c[1] - home[1]]),
        };
        if let Some(anchor) = anchor {
            let d = [x[0] - anchor[0], x[1] - anchor[1]];
            let dist = d[0].hypot(d[1]);
            let stretch = dist - f64::from(tether.length.max(0.0));
            if dist > 1e-6 && !(tether.rope && stretch <= 0.0) {
                let n = [d[0] / dist, d[1] / dist];
                let w = f64::from(tether.spring.omega());
                let (k, c) = (w * w, 2.0 * f64::from(tether.spring.zeta()) * w);
                let along = v[0] * n[0] + v[1] * n[1];
                for i in 0..2 {
                    a[i] -= (k * stretch + c * along) * n[i];
                }
            }
        }
    }
    a
}

/// The walls of `body` on axis `i`, low then high.
fn walls_of(body: &Body, i: usize) -> Option<(f64, f64)> {
    body.bounds
        .map(|(min, max)| (f64::from(min[i].min(max[i])), f64::from(max[i].max(min[i]))))
}

/// Acceleration left once walls the body rests against hold it back.
fn unsupported(body: &Body, x: [f64; 2], a: [f64; 2]) -> [f64; 2] {
    [0, 1].map(|i| match walls_of(body, i) {
        Some((lo, hi)) if (x[i] >= hi - 0.5 && a[i] > 0.0) || (x[i] <= lo + 0.5 && a[i] < 0.0) => {
            0.0
        }
        _ => a[i],
    })
}

/// Start stepping bodies that forces would move from rest.
fn wake(world: &mut World, now: f64) {
    if motion::reduced_motion(world) {
        return;
    }
    for entity in world.entities_with::<Body>() {
        if !forced(world, entity)
            || world.has::<Stepped>(entity)
            || world.has::<Coast>(entity)
            || is_dragging(world, entity)
        {
            continue;
        }
        let Some(body) = world.get::<Body>(entity).copied() else {
            continue;
        };
        let x = offset(world, entity).map(f64::from);
        if !held_up(world, entity, &body, x) {
            world.insert(
                entity,
                Stepped {
                    x,
                    v: [0.0; 2],
                    t: now,
                },
            );
        }
    }
}

/// Step every body under forces to `t`: forces, friction, walls, rest.
fn pull(world: &mut World, t: f64) {
    for entity in world.entities_with::<Stepped>() {
        let (Some(mut s), Some(body)) = (
            world.get::<Stepped>(entity).copied(),
            world.get::<Body>(entity).copied(),
        ) else {
            world.remove::<Stepped>(entity);
            continue;
        };
        let dt = t - s.t;
        if dt <= 0.0 {
            continue;
        }
        let a = acceleration(world, entity, s.x, s.v);
        let decay = (-body.k() * dt).exp();
        let mask = world
            .get::<Draggable>(entity)
            .map_or([true; 2], |d| d.axis.mask());
        let mut hits = Vec::new();
        for i in 0..2 {
            if !mask[i] {
                s.v[i] = 0.0;
                continue;
            }
            s.v[i] = (s.v[i] + a[i] * dt) * decay;
            s.x[i] += s.v[i] * dt;
            if let Some((lo, hi)) = walls_of(&body, i) {
                let wall = if s.x[i] > hi {
                    Some(hi)
                } else if s.x[i] < lo {
                    Some(lo)
                } else {
                    None
                };
                if let Some(wall) = wall {
                    let speed = s.v[i].abs();
                    if speed > MIN_BOUNCE {
                        hits.push(BodyHit {
                            entity,
                            axis: i,
                            speed: speed as f32,
                        });
                    }
                    s.x[i] = wall;
                    // Stepped bodies bounce off spring walls softly.
                    let e = match body.walls {
                        Walls::Bounce(e) => f64::from(e.clamp(0.0, 1.0)),
                        Walls::Spring(_) => 0.3,
                        Walls::Stop => 0.0,
                    };
                    s.v[i] = if speed * e < MIN_BOUNCE {
                        0.0
                    } else {
                        -s.v[i] * e
                    };
                }
            }
        }
        s.t = t;
        for (i, prop) in [Prop::X, Prop::Y].into_iter().enumerate() {
            motion::set(world, entity, prop, s.x[i] as f32);
        }
        for hit in hits {
            crate::event::send(world, hit);
        }
        world.insert(entity, s);
    }
}

/// Whether forces on `entity` at offset `x` are held back: by walls it
/// rests against, or by a solid it is pressed into.
fn held_up(world: &World, entity: Entity, body: &Body, x: [f64; 2]) -> bool {
    let free = unsupported(body, x, acceleration(world, entity, x, [0.0; 2]));
    let force = free[0].hypot(free[1]);
    if force < REST_FORCE {
        return true;
    }
    let dir = [(free[0] / force) as f32, (free[1] / force) as f32];
    rests_on(world, entity, dir)
}

/// A solid under the same parent lies just beyond `entity` along `dir`.
fn rests_on(world: &World, entity: Entity, dir: [f32; 2]) -> bool {
    let t = motion::clock_seconds_now(world);
    let Some(mut probe) = solid(world, entity, t) else {
        return false;
    };
    probe.center[0] += dir[0];
    probe.center[1] += dir[1];
    world.entities_with::<Collider>().into_iter().any(|other| {
        other != entity
            && solid(world, other, t).is_some_and(|o| {
                o.parent == probe.parent
                    && manifold(&probe, &o)
                        .is_some_and(|(n, _)| n[0] * dir[0] + n[1] * dir[1] > 0.5)
            })
    })
}

/// Put to sleep bodies under forces that are slow and held up, after this
/// sub-step's contacts have had their say.
fn rest(world: &mut World) {
    for entity in world.entities_with::<Stepped>() {
        let (Some(mut s), Some(body)) = (
            world.get::<Stepped>(entity).copied(),
            world.get::<Body>(entity).copied(),
        ) else {
            continue;
        };
        // A body held up still picks up a step or two of its force before
        // contacts take it back; that much speed is still rest.
        let a = acceleration(world, entity, s.x, [0.0; 2]);
        let still = REST_SPEED.max(a[0].hypot(a[1]) * SUBSTEP * 2.0);
        if s.v[0].hypot(s.v[1]) >= still || !held_up(world, entity, &body, s.x) {
            continue;
        }
        world.remove::<Stepped>(entity);
        // Resting against a wall it is pressed into: sit on it exactly.
        let pressed = acceleration(world, entity, s.x, [0.0; 2]);
        for i in 0..2 {
            if let Some((lo, hi)) = walls_of(&body, i) {
                if s.x[i] >= hi - 0.5 && pressed[i] > 0.0 {
                    s.x[i] = hi;
                } else if s.x[i] <= lo + 0.5 && pressed[i] < 0.0 {
                    s.x[i] = lo;
                }
            }
        }
        for (i, prop) in [Prop::X, Prop::Y].into_iter().enumerate() {
            motion::set(world, entity, prop, s.x[i] as f32);
        }
        let at = s.x.map(|v| v as f32);
        crate::event::send(world, BodySettled { entity, offset: at });
    }
}

/// Longest sub-step, in seconds, at which coasts meet each other. Short
/// enough that a body moving 2000 points a second travels 8 points per step.
const SUBSTEP: f64 = 0.004;

#[derive(Clone, Copy, Debug, Default)]
struct PhysicsClock {
    last: Option<f64>,
}

/// Advance coasts and contacts from the last frame to `now` in sub-steps.
fn simulate(world: &mut World, now: f64) {
    let last = world
        .resource::<PhysicsClock>()
        .and_then(|c| c.last)
        .filter(|l| *l <= now)
        .unwrap_or(now);
    world.insert_resource(PhysicsClock { last: Some(now) });
    let span = now - last;
    let steps = ((span / SUBSTEP).ceil() as usize).clamp(1, 64);
    wake(world, last);
    for i in 1..=steps {
        let t = last + span * i as f64 / steps as f64;
        coast(world, t);
        pull(world, t);
        contacts(world, t);
        rest(world);
    }
    sprung(world);
}

/// Outline a [`Collider`] uses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shape {
    /// A circle when the entity is square with a [`crate::Radius`] of at
    /// least half its side; otherwise its rectangle.
    #[default]
    Auto,
    /// The largest circle in its rectangle.
    Circle,
    /// Its layout rectangle.
    Rect,
}

/// Makes an entity solid to other colliders under the same parent.
///
/// A collider with a [`Body`] is pushed and bounced by contacts, keeping
/// momentum by `mass`; one without is a fixed obstacle. A body being
/// dragged pushes others aside without being pushed back. Contacts are
/// resolved in sub-steps of at most 4 ms, so a run of frames is
/// reproducible under a fixed clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Collider {
    /// Outline.
    pub shape: Shape,
    /// Mass; `None` uses the area in square points.
    pub mass: Option<f32>,
    /// Fraction of the closing speed kept after a contact. The smaller of
    /// the two colliders' values applies.
    pub restitution: f32,
}

impl Default for Collider {
    fn default() -> Self {
        Self {
            shape: Shape::Auto,
            mass: None,
            restitution: 0.6,
        }
    }
}

impl Collider {
    /// Auto shape, mass by area, 60% restitution.
    pub fn new() -> Self {
        Self::default()
    }

    /// Use the largest circle in the rectangle.
    pub fn circle(mut self) -> Self {
        self.shape = Shape::Circle;
        self
    }

    /// Use the rectangle.
    pub fn rect(mut self) -> Self {
        self.shape = Shape::Rect;
        self
    }

    /// Set the mass.
    pub fn mass(mut self, mass: f32) -> Self {
        self.mass = Some(mass);
        self
    }

    /// Set the restitution.
    pub fn restitution(mut self, restitution: f32) -> Self {
        self.restitution = restitution;
        self
    }
}

impl Component for Collider {}

/// Two colliders met.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyContact {
    /// One collider.
    pub a: Entity,
    /// The other.
    pub b: Entity,
    /// Closing speed along the contact normal, in points per second.
    pub speed: f32,
}
impl Event for BodyContact {}

/// One collider in a sub-step.
#[derive(Clone, Copy, Debug)]
struct Solid {
    entity: Entity,
    parent: Option<Entity>,
    home: [f32; 2],
    center: [f32; 2],
    half: [f32; 2],
    circle: Option<f32>,
    inverse_mass: f32,
    restitution: f32,
    velocity: [f32; 2],
    moved: bool,
}

fn solid(world: &World, entity: Entity, t: f64) -> Option<Solid> {
    if world.has::<crate::Hidden>(entity) {
        return None;
    }
    let collider = *world.get::<Collider>(entity)?;
    let rect = *world.get::<Rect>(entity)?;
    let half = [rect.w * 0.5, rect.h * 0.5];
    let home = [rect.x + half[0], rect.y + half[1]];
    let at = offset(world, entity);
    let square = (rect.w - rect.h).abs() < 0.5;
    let rounded = world
        .get::<crate::Radius>(entity)
        .is_some_and(|r| r.0 >= half[0].min(half[1]) - 0.5);
    let circle = match collider.shape {
        Shape::Circle => Some(half[0].min(half[1])),
        Shape::Rect => None,
        Shape::Auto => (square && rounded).then_some(half[0]),
    };
    let dragged = is_dragging(world, entity);
    let movable = world.has::<Body>(entity) && !dragged;
    let mass = collider
        .mass
        .filter(|m| m.is_finite() && *m > 0.0)
        .unwrap_or((rect.w * rect.h).max(1.0));
    let velocity = if dragged {
        world
            .resource::<Grabs>()
            .and_then(|g| g.0.as_ref())
            .map_or([0.0; 2], |g| g.tracker.velocity())
    } else if let Some(stepped) = world.get::<Stepped>(entity) {
        stepped.v.map(|v| v as f32)
    } else if let (Some(coast), Some(body)) =
        (world.get::<Coast>(entity), world.get::<Body>(entity))
    {
        let k = body.k();
        [0, 1].map(|a| coast.axes[a].map_or(0.0, |s| s.at(k, t).1 as f32))
    } else {
        [0.0; 2]
    };
    Some(Solid {
        entity,
        parent: world.get::<Parent>(entity).map(|p| p.entity),
        home,
        center: [home[0] + at[0], home[1] + at[1]],
        half,
        circle,
        inverse_mass: if movable { 1.0 / mass } else { 0.0 },
        restitution: collider.restitution.clamp(0.0, 1.0),
        velocity,
        moved: false,
    })
}

/// Normal from `a` to `b` and how deep they overlap.
fn manifold(a: &Solid, b: &Solid) -> Option<([f32; 2], f32)> {
    let d = [b.center[0] - a.center[0], b.center[1] - a.center[1]];
    match (a.circle, b.circle) {
        (Some(ra), Some(rb)) => {
            let dist = d[0].hypot(d[1]);
            if dist >= ra + rb {
                return None;
            }
            let n = if dist > 1e-4 {
                [d[0] / dist, d[1] / dist]
            } else {
                [1.0, 0.0]
            };
            Some((n, ra + rb - dist))
        }
        (Some(r), None) => circle_rect(a.center, r, b.center, b.half),
        (None, Some(r)) => {
            circle_rect(b.center, r, a.center, a.half).map(|(n, depth)| ([-n[0], -n[1]], depth))
        }
        (None, None) => {
            let px = a.half[0] + b.half[0] - d[0].abs();
            let py = a.half[1] + b.half[1] - d[1].abs();
            if px <= 0.0 || py <= 0.0 {
                None
            } else if px < py {
                Some(([d[0].signum(), 0.0], px))
            } else {
                Some(([0.0, d[1].signum()], py))
            }
        }
    }
}

/// Contact from a circle at `c` (radius `r`) to a rectangle at `center`.
fn circle_rect(c: [f32; 2], r: f32, center: [f32; 2], half: [f32; 2]) -> Option<([f32; 2], f32)> {
    let q = [0, 1].map(|a| c[a].clamp(center[a] - half[a], center[a] + half[a]));
    let v = [q[0] - c[0], q[1] - c[1]];
    let dist = v[0].hypot(v[1]);
    if dist > 1e-4 {
        return (dist < r).then(|| ([v[0] / dist, v[1] / dist], r - dist));
    }
    // The circle's centre is inside the rectangle: push out the short way.
    let d = [center[0] - c[0], center[1] - c[1]];
    let px = half[0] + r - d[0].abs();
    let py = half[1] + r - d[1].abs();
    Some(if px < py {
        ([d[0].signum(), 0.0], px)
    } else {
        ([0.0, d[1].signum()], py)
    })
}

/// Separate overlapping colliders and exchange momentum along each contact.
fn contacts(world: &mut World, t: f64) {
    let mut solids: Vec<Solid> = world
        .entities_with::<Collider>()
        .into_iter()
        .filter_map(|e| solid(world, e, t))
        .collect();
    if solids.len() < 2 {
        return;
    }
    let mut met = Vec::new();
    for i in 0..solids.len() {
        for j in i + 1..solids.len() {
            let (left, right) = solids.split_at_mut(j);
            let (a, b) = (&mut left[i], &mut right[0]);
            if a.parent != b.parent {
                continue;
            }
            let sum = a.inverse_mass + b.inverse_mass;
            if sum <= 0.0 {
                continue;
            }
            let Some((n, depth)) = manifold(a, b) else {
                continue;
            };
            for axis in 0..2 {
                a.center[axis] -= n[axis] * depth * a.inverse_mass / sum;
                b.center[axis] += n[axis] * depth * b.inverse_mass / sum;
            }
            let closing =
                (b.velocity[0] - a.velocity[0]) * n[0] + (b.velocity[1] - a.velocity[1]) * n[1];
            if closing < 0.0 {
                let e = a.restitution.min(b.restitution);
                let j = -(1.0 + e) * closing / sum;
                for axis in 0..2 {
                    a.velocity[axis] -= n[axis] * j * a.inverse_mass;
                    b.velocity[axis] += n[axis] * j * b.inverse_mass;
                }
                met.push(BodyContact {
                    a: a.entity,
                    b: b.entity,
                    speed: -closing,
                });
            }
            a.moved = true;
            b.moved = true;
        }
    }
    for s in solids
        .into_iter()
        .filter(|s| s.moved && s.inverse_mass > 0.0)
    {
        let mask = world
            .get::<Draggable>(s.entity)
            .map_or([true; 2], |d| d.axis.mask());
        let before = offset(world, s.entity);
        let at = [0, 1].map(|a| {
            if mask[a] {
                s.center[a] - s.home[a]
            } else {
                before[a]
            }
        });
        for (a, prop) in [Prop::X, Prop::Y].into_iter().enumerate() {
            motion::set(world, s.entity, prop, at[a]);
        }
        start_coast(world, s.entity, at, s.velocity, t);
    }
    for contact in met {
        crate::event::send(world, contact);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet() -> Draggable {
        Draggable::new()
            .axis(DragAxis::Y)
            .bounds([0.0, 0.0], [0.0, 400.0])
            .snaps([[0.0, 0.0], [0.0, 200.0], [0.0, 400.0]])
    }

    #[test]
    fn projection_coasts_further_at_a_slower_deceleration() {
        let normal = project(0.0, 800.0, ScrollPhysics::NORMAL);
        let fast = project(0.0, 800.0, ScrollPhysics::FAST);
        assert!(normal > fast && fast > 0.0);
        assert_eq!(project(5.0, f32::NAN, ScrollPhysics::NORMAL), 5.0);
    }

    #[test]
    fn a_slow_release_lands_on_the_nearest_snap_and_a_flick_carries() {
        let s = sheet();
        assert_eq!(s.landing([0.0, 120.0], [0.0, 0.0]), ([0.0, 200.0], Some(1)));
        assert_eq!(s.landing([0.0, 90.0], [0.0, 0.0]), ([0.0, 0.0], Some(0)));
        // A downward flick from near the top carries past the middle.
        assert_eq!(
            s.landing([0.0, 40.0], [0.0, 900.0]),
            ([0.0, 400.0], Some(2))
        );
        // Sideways speed is ignored on a vertical drag.
        assert_eq!(s.landing([0.0, 120.0], [5000.0, 0.0]).1, Some(1));
    }

    #[test]
    fn without_snaps_a_throw_rests_where_it_coasts_inside_the_bounds() {
        let free = Draggable::new().bounds([-100.0, -100.0], [100.0, 100.0]);
        let (rest, snap) = free.landing([0.0, 0.0], [100.0, 0.0]);
        assert!(snap.is_none());
        assert!((rest[0] - project(0.0, 100.0, free.deceleration)).abs() < 1e-3);
        assert_eq!(
            free.landing([0.0, 0.0], [5000.0, -5000.0]).0,
            [100.0, -100.0]
        );
    }
}
