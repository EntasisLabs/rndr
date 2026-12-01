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
/// (UIKit's model; [`ScrollPhysics::NORMAL`] and [`ScrollPhysics::FAST`]).
///
/// ```
/// use rndr_core::motion::ScrollPhysics;
/// use rndr_core::physics::project;
///
/// assert_eq!(project(10.0, 0.0, ScrollPhysics::NORMAL), 10.0);
/// // 1000 pt/s at the normal rate coasts 499 points.
/// assert!((project(0.0, 1000.0, ScrollPhysics::NORMAL) - 499.0).abs() < 0.5);
/// ```
pub fn project(position: f32, velocity: f32, deceleration: f32) -> f32 {
    if !velocity.is_finite() || !deceleration.is_finite() {
        return position;
    }
    let rate = deceleration.clamp(0.5, 0.99999);
    position + velocity / 1000.0 * rate / (1.0 - rate)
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
    /// Only a press inside this entity (and its children) starts a drag.
    pub handle: Option<Entity>,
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
    chain.iter().copied().find(|&e| {
        world.get::<Draggable>(e).is_some_and(|d| match d.handle {
            Some(handle) => chain.contains(&handle),
            None => true,
        })
    })
}

/// A press on `hit` belongs to a draggable, so scrolling leaves it alone.
pub(crate) fn claims(world: &World, hit: Entity) -> bool {
    grabbed(world, hit).is_some()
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
    let Some(pointer) = world.resource::<Input>().map(|i| i.pointer) else {
        return;
    };
    let now = motion::clock_seconds(world);
    let mut grab = world.resource_mut::<Grabs>().and_then(|g| g.0.take());
    if pointer.pressed && grab.is_none() {
        if let Some(entity) = hit_test(world, pointer.position[0], pointer.position[1])
            .and_then(|hit| grabbed(world, hit))
        {
            // Catch a throw where it is drawn.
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
    if g.active || at != target {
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
