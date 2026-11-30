//! Choreography: offset one motion across a group so it reads as a single
//! gesture: a list that cascades in, digits that roll right to left.

use super::{animate, enter, exit, settings, Anim, Prop, Transition};
use crate::entity::Entity;
use crate::world::World;

/// Where a [`Stagger`] starts counting from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StaggerFrom {
    /// The first entity moves first.
    #[default]
    Start,
    /// The last entity moves first.
    End,
    /// The middle moves first and the motion spreads to both ends.
    Center,
    /// The entity at this index moves first and the motion spreads out from it.
    Index(usize),
}

/// Delays that offset one motion across a group.
///
/// Neighbours start `step` seconds apart, counted from `from`. `max_total`
/// caps the spread, so a long list compresses its steps instead of dragging.
/// Under reduced motion the whole group moves together.
///
/// ```
/// use rndr_core::motion::{Stagger, StaggerFrom};
///
/// let cascade = Stagger::new(0.04).from(StaggerFrom::Center);
/// assert_eq!(cascade.delay(2, 5), 0.0);
/// assert!((cascade.delay(0, 5) - 0.08).abs() < 1e-6);
/// // A cap spreads 101 entities across at most 0.5 seconds.
/// let long = Stagger::new(0.04).max_total(0.5);
/// assert!((long.delay(100, 101) - 0.5).abs() < 1e-6);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stagger {
    /// Seconds between neighbours.
    pub step: f32,
    /// Longest spread in seconds, from the first start to the last.
    pub max_total: f32,
    /// Which entity moves first.
    pub from: StaggerFrom,
}

impl Stagger {
    /// Neighbours `step` seconds apart from the start, with no cap.
    pub const fn new(step: f32) -> Self {
        Self {
            step,
            max_total: f32::INFINITY,
            from: StaggerFrom::Start,
        }
    }

    /// Same stagger counted from another entity.
    pub const fn from(mut self, from: StaggerFrom) -> Self {
        self.from = from;
        self
    }

    /// Same stagger with its spread capped at `seconds`.
    pub const fn max_total(mut self, seconds: f32) -> Self {
        self.max_total = seconds;
        self
    }

    /// Delay in seconds for entity `index` of `count`.
    pub fn delay(&self, index: usize, count: usize) -> f32 {
        if count < 2 || index >= count {
            return 0.0;
        }
        let rank = |origin: f32| (index as f32 - origin).abs();
        let last = (count - 1) as f32;
        let (rank, span) = match self.from {
            StaggerFrom::Start => (index as f32, last),
            StaggerFrom::End => (last - index as f32, last),
            StaggerFrom::Center => {
                let mid = last * 0.5;
                (rank(mid), mid)
            }
            StaggerFrom::Index(origin) => {
                let origin = origin.min(count - 1) as f32;
                (rank(origin), origin.max(last - origin))
            }
        };
        let step = if self.step.is_finite() {
            self.step.max(0.0)
        } else {
            0.0
        };
        let step = if self.max_total.is_finite() && span > 0.0 {
            step.min(self.max_total.max(0.0) / span)
        } else {
            step
        };
        rank * step
    }

    fn delays(&self, world: &World, count: usize) -> impl Iterator<Item = f32> + '_ {
        let together = settings(world).reduced_motion;
        (0..count).map(move |i| if together { 0.0 } else { self.delay(i, count) })
    }
}

fn later(anim: Anim, delay: f32) -> Anim {
    let base = if anim.delay.is_finite() {
        anim.delay.max(0.0)
    } else {
        0.0
    };
    anim.delay(base + delay)
}

/// [`enter`] each entity, offset by `stagger`. Each holds its hidden values
/// until its turn, so a list cascades in from nothing.
pub fn stagger_enter(
    world: &mut World,
    entities: &[Entity],
    transition: Transition,
    stagger: Stagger,
) {
    let delays: Vec<f32> = stagger.delays(world, entities.len()).collect();
    for (&entity, delay) in entities.iter().zip(delays) {
        let anim = later(transition.anim, delay);
        enter(world, entity, transition.with_anim(anim));
    }
}

/// [`exit`] each entity, offset by `stagger`. Each despawns once its own
/// exit settles.
pub fn stagger_exit(
    world: &mut World,
    entities: &[Entity],
    transition: Transition,
    stagger: Stagger,
) {
    let delays: Vec<f32> = stagger.delays(world, entities.len()).collect();
    for (&entity, delay) in entities.iter().zip(delays) {
        let anim = later(transition.anim, delay);
        exit(world, entity, transition.with_anim(anim));
    }
}

/// [`animate`] one property of each entity to `target`, offset by `stagger`.
pub fn stagger_animate(
    world: &mut World,
    entities: &[Entity],
    prop: Prop,
    target: f32,
    anim: impl Into<Anim>,
    stagger: Stagger,
) {
    let anim = anim.into();
    let delays: Vec<f32> = stagger.delays(world, entities.len()).collect();
    for (&entity, delay) in entities.iter().zip(delays) {
        animate(world, entity, prop, target, later(anim, delay));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delays_count_from_each_origin() {
        let s = Stagger::new(0.1);
        assert_eq!(
            (0..4).map(|i| s.delay(i, 4)).collect::<Vec<_>>(),
            [0.0, 0.1, 0.2, 0.3].map(|d: f32| d).to_vec()
        );
        let end = s.from(StaggerFrom::End);
        assert!((end.delay(0, 4) - 0.3).abs() < 1e-6);
        assert_eq!(end.delay(3, 4), 0.0);
        let at = s.from(StaggerFrom::Index(1));
        assert_eq!(at.delay(1, 4), 0.0);
        assert!((at.delay(3, 4) - 0.2).abs() < 1e-6);
        // An origin past the end clamps to the last entity.
        assert_eq!(s.from(StaggerFrom::Index(99)).delay(3, 4), 0.0);
    }

    #[test]
    fn cap_compresses_steps_and_bad_input_is_quiet() {
        let capped = Stagger::new(0.1).max_total(0.15);
        assert!((capped.delay(3, 4) - 0.15).abs() < 1e-6);
        assert!((capped.delay(1, 4) - 0.05).abs() < 1e-6);
        assert_eq!(Stagger::new(0.1).delay(0, 1), 0.0);
        assert_eq!(Stagger::new(0.1).delay(5, 3), 0.0);
        assert_eq!(Stagger::new(f32::NAN).delay(2, 3), 0.0);
        assert_eq!(Stagger::new(-1.0).delay(2, 3), 0.0);
        assert_eq!(Stagger::new(0.1).max_total(-1.0).delay(2, 3), 0.0);
    }

    fn list(sim: &mut crate::Sim) -> Vec<Entity> {
        (0..3)
            .map(|_| sim.world().spawn((crate::Layout::column(),)))
            .collect()
    }
    fn opacity(sim: &mut crate::Sim, e: Entity) -> f32 {
        sim.world().get::<crate::Opacity>(e).map_or(1.0, |o| o.0)
    }

    #[test]
    fn a_staggered_enter_cascades_then_settles() {
        use std::time::Duration;
        let mut sim = crate::Sim::new();
        let items = list(&mut sim);
        let fade = Transition::fade()
            .with_anim(super::super::Curve::tween(0.2, super::super::Easing::Linear).into());
        stagger_enter(sim.world(), &items, fade, Stagger::new(0.1));
        sim.update();
        sim.advance(Duration::from_millis(150));
        sim.update();
        let [a, b, c] = [items[0], items[1], items[2]].map(|e| opacity(&mut sim, e));
        assert!(a > b && b > 0.0, "first leads: {a} {b}");
        assert_eq!(c, 0.0, "the last still waits hidden");
        sim.advance(Duration::from_secs(1));
        sim.update();
        for e in items {
            assert_eq!(opacity(&mut sim, e), 1.0);
        }
        assert!(!super::super::animating(sim.world()));
    }

    #[test]
    fn reduced_motion_moves_the_group_together() {
        use std::time::Duration;
        let mut sim = crate::Sim::new();
        sim.world().insert_resource(super::super::MotionSettings {
            reduced_motion: true,
            ..Default::default()
        });
        let items = list(&mut sim);
        stagger_enter(sim.world(), &items, Transition::fade(), Stagger::new(0.5));
        sim.update();
        sim.advance(Duration::from_millis(90));
        sim.update();
        let first = opacity(&mut sim, items[0]);
        assert!(first > 0.0);
        for &e in &items[1..] {
            assert_eq!(opacity(&mut sim, e), first);
        }
    }
}
