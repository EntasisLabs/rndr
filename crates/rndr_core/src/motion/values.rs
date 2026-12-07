//! Numbers of the application's own that the motion runtime animates: a
//! highlight a painter draws, a fade it applies itself. They belong to no
//! entity and write no component; a key names each one, and anything that
//! can read the world can read it.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use super::track::{Eps, Lane};
use super::{now, settings, Anim, Curve, MotionClock};
use crate::world::World;

/// Below these a value's remaining distance and speed are invisible, for
/// values on the scale of `0.0..=1.0`.
const EPS: Eps = Eps {
    pos: 1.0e-4,
    vel: 1.0e-3,
};

#[derive(Default)]
struct Values(HashMap<u64, Lane>);

fn id(key: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    hasher.finish()
}

/// Animate the value named `key` to `target`.
///
/// The first time a key is named, its value starts at `target`: like an
/// entity, nothing animates on first mount. [`set_value`] first to animate
/// in from somewhere. After that it glides from the value and velocity
/// presented now, and an unchanged target keeps the motion already running.
/// Under reduced motion it jumps. While it moves, [`super::animating`] is
/// true, so the runtime keeps frames coming.
///
/// Keys are shared by the whole world: name them for what owns them, such
/// as `("profile.lift", item)`.
pub fn animate_value(world: &mut World, key: impl Hash, target: f32, anim: impl Into<Anim>) {
    let anim = if settings(world).reduced_motion {
        Anim {
            curve: Curve::Instant,
            velocity: None,
            ..anim.into()
        }
    } else {
        anim.into()
    };
    let now = now(world);
    let lane = lanes(world)
        .entry(id(key))
        .or_insert_with(|| Lane::new(target, EPS));
    lane.animate(now, target, anim);
    // Only a moving value asks for frames: a painter that names a settled
    // value every frame must not keep the runtime awake.
    if lane.is_moving(now) {
        if let Some(clock) = world.resource_mut::<MotionClock>() {
            clock.active += 1;
        }
    }
}

/// Jump the value named `key` to `value`, stopping any animation.
pub fn set_value(world: &mut World, key: impl Hash, value: f32) {
    now(world);
    let mut lane = Lane::new(value, EPS);
    lane.set(value);
    lanes(world).insert(id(key), lane);
}

/// The value named `key` as presented at the current motion time, or
/// `None` before it was first named.
pub fn value_of(world: &World, key: impl Hash) -> Option<f32> {
    let now = world
        .resource::<MotionClock>()
        .map_or(0.0, |clock| clock.now);
    let lane = world.resource::<Values>()?.0.get(&id(key))?;
    Some(lane.sample(now).0)
}

/// Forget the value named `key`; naming it again starts it afresh.
pub fn forget_value(world: &mut World, key: impl Hash) {
    if let Some(values) = world.resource_mut::<Values>() {
        values.0.remove(&id(key));
    }
}

fn lanes(world: &mut World) -> &mut HashMap<u64, Lane> {
    if world.resource::<Values>().is_none() {
        world.insert_resource(Values::default());
    }
    &mut world.resource_mut::<Values>().unwrap().0
}

/// Settle values that arrived, and count those still moving.
pub(super) fn step(world: &mut World, now: f64) -> usize {
    let Some(values) = world.resource_mut::<Values>() else {
        return 0;
    };
    values
        .0
        .values_mut()
        .map(|lane| usize::from(lane.settle(now)))
        .sum()
}
