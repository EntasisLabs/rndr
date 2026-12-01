//! Sequencing: phases of motion that run one after another, each starting
//! when everything in the one before it has settled.
//!
//! A phase holds one or more [`Step`]s that start together. The next phase
//! starts on the frame after the last motion of the current one settles, so
//! springs end where they naturally come to rest and the same property can
//! be chained (rise, then fall back) without the second motion replacing the
//! first. [`Step::Wait`] holds a phase open for a fixed time.

use std::collections::VecDeque;

use super::{
    animate, animate_color, enter, exit, now, play, settings, Anim, ColorProp, Keyframes, Motion,
    Prop, Transition,
};
use crate::entity::Entity;
use crate::event::Event;
use crate::style::Color;
use crate::world::World;

/// One motion in a [`Sequence`] phase.
#[derive(Clone, Debug)]
pub enum Step {
    /// [`animate`] a property.
    Animate {
        /// Entity to move.
        entity: Entity,
        /// Property to move.
        prop: Prop,
        /// Value to move to.
        target: f32,
        /// How it moves.
        anim: Anim,
    },
    /// [`animate_color`] a colour.
    Color {
        /// Entity to recolour.
        entity: Entity,
        /// Which colour.
        prop: ColorProp,
        /// Colour to move to.
        target: Color,
        /// How it moves.
        anim: Anim,
    },
    /// [`play`] a keyframe track. An endless track never settles, so its
    /// phase never ends.
    Play {
        /// Entity to move.
        entity: Entity,
        /// Property the track drives.
        prop: Prop,
        /// The track.
        track: Keyframes,
    },
    /// [`enter`] an entity.
    Enter {
        /// Entity that appears.
        entity: Entity,
        /// How it appears.
        transition: Transition,
    },
    /// [`exit`] an entity; it despawns when its exit settles.
    Exit {
        /// Entity that leaves.
        entity: Entity,
        /// How it leaves.
        transition: Transition,
    },
    /// Hold the phase open for this many seconds. Skipped under reduced motion.
    Wait(f32),
}

impl Step {
    /// [`Step::Animate`].
    pub fn animate(entity: Entity, prop: Prop, target: f32, anim: impl Into<Anim>) -> Self {
        Self::Animate {
            entity,
            prop,
            target,
            anim: anim.into(),
        }
    }

    /// [`Step::Color`].
    pub fn color(entity: Entity, prop: ColorProp, target: Color, anim: impl Into<Anim>) -> Self {
        Self::Color {
            entity,
            prop,
            target,
            anim: anim.into(),
        }
    }

    /// [`Step::Play`].
    pub fn play(entity: Entity, prop: Prop, track: Keyframes) -> Self {
        Self::Play {
            entity,
            prop,
            track,
        }
    }

    /// [`Step::Enter`].
    pub fn enter(entity: Entity, transition: Transition) -> Self {
        Self::Enter { entity, transition }
    }

    /// [`Step::Exit`].
    pub fn exit(entity: Entity, transition: Transition) -> Self {
        Self::Exit { entity, transition }
    }
}

/// Phases of motion run in order.
///
/// ```
/// use rndr_core::motion::{self, Curve, Prop, Sequence, Step, Transition};
/// use rndr_core::*;
///
/// let mut sim = Sim::new();
/// let card = sim.world().spawn((Layout::column(),));
/// let badge = sim.world().spawn((Layout::column(),));
/// let lift = Curve::spring(0.3, 0.0);
/// // Lift the card, then pop the badge in while the card settles back.
/// let id = motion::sequence(
///     sim.world(),
///     Sequence::new()
///         .then(Step::animate(card, Prop::Y, -12.0, lift))
///         .then(Step::animate(card, Prop::Y, 0.0, lift))
///         .with(Step::enter(badge, Transition::fade())),
/// );
/// assert!(motion::is_sequencing(sim.world(), id));
/// ```
#[derive(Clone, Debug, Default)]
pub struct Sequence {
    phases: Vec<Vec<Step>>,
}

impl Sequence {
    /// No phases yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Start a new phase with `step`, after the current last phase settles.
    pub fn then(mut self, step: Step) -> Self {
        self.phases.push(vec![step]);
        self
    }

    /// Add `step` to the last phase, so it starts together with it. Starts
    /// the first phase when there is none.
    pub fn with(mut self, step: Step) -> Self {
        match self.phases.last_mut() {
            Some(phase) => phase.push(step),
            None => self.phases.push(vec![step]),
        }
        self
    }

    /// A phase that only waits `seconds`.
    pub fn wait(self, seconds: f32) -> Self {
        self.then(Step::Wait(seconds))
    }

    /// Number of phases.
    pub fn len(&self) -> usize {
        self.phases.len()
    }

    /// Whether there are no phases.
    pub fn is_empty(&self) -> bool {
        self.phases.is_empty()
    }
}

/// A running [`sequence`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SequenceId(u64);

/// A [`sequence`]'s last phase settled. Not sent for a cancelled one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SequenceFinished {
    /// The sequence that finished.
    pub id: SequenceId,
}

impl Event for SequenceFinished {}

/// What a phase waits on.
#[derive(Clone, Copy, Debug)]
enum Watch {
    /// These lanes (one bit each) settle and run no track, or the entity is gone.
    Lanes(Entity, u32),
    /// This colour settles, or the entity is gone.
    Color(Entity, ColorProp),
}

#[derive(Debug)]
struct Running {
    id: SequenceId,
    phases: VecDeque<Vec<Step>>,
    watching: Vec<Watch>,
    until: f64,
}

#[derive(Debug, Default)]
pub(super) struct Sequences {
    next: u64,
    running: Vec<Running>,
}

/// Start `sequence`: its first phase starts now. Phases still to come are
/// dropped if the app [`cancel_sequence`]s it.
pub fn sequence(world: &mut World, sequence: Sequence) -> SequenceId {
    let now = now(world);
    let mut all = take(world).unwrap_or_default();
    let id = SequenceId(all.next);
    all.next += 1;
    let mut running = Running {
        id,
        phases: sequence.phases.into(),
        watching: Vec::new(),
        until: now,
    };
    let finished = run(world, &mut running, now, true);
    if !finished {
        all.running.push(running);
    }
    world.insert_resource(all);
    if finished {
        crate::event::send(world, SequenceFinished { id });
    }
    id
}

/// Stop `id` from starting more phases. Motion it already started runs on.
/// Returns whether it was still running.
pub fn cancel_sequence(world: &mut World, id: SequenceId) -> bool {
    let Some(all) = world.resource_mut::<Sequences>() else {
        return false;
    };
    let before = all.running.len();
    all.running.retain(|r| r.id != id);
    all.running.len() != before
}

/// `id` still has a phase running or to come.
pub fn is_sequencing(world: &World, id: SequenceId) -> bool {
    world
        .resource::<Sequences>()
        .is_some_and(|all| all.running.iter().any(|r| r.id == id))
}

/// Take the running sequences out of the world while they start motion.
fn take(world: &mut World) -> Option<Sequences> {
    world.resource_mut::<Sequences>().map(std::mem::take)
}

/// Some sequence is still running.
pub(super) fn any(world: &World) -> bool {
    world
        .resource::<Sequences>()
        .is_some_and(|all| !all.running.is_empty())
}

/// Start each sequence's next phase once its current one has settled.
/// Runs before motion is sampled, so a phase started here moves this frame.
pub(super) fn advance(world: &mut World, now: f64) {
    let Some(mut all) = take(world) else {
        return;
    };
    let mut finished = Vec::new();
    all.running.retain_mut(|running| {
        let done = run(world, running, now, false);
        if done {
            finished.push(running.id);
        }
        !done
    });
    world.insert_resource(all);
    for id in finished {
        crate::event::send(world, SequenceFinished { id });
    }
}

/// Start phases while the current one has settled. `true` when none are left.
fn run(world: &mut World, running: &mut Running, now: f64, fresh: bool) -> bool {
    let mut fresh = fresh;
    loop {
        if !fresh && !settled(world, running, now) {
            return false;
        }
        fresh = false;
        let Some(phase) = running.phases.pop_front() else {
            return true;
        };
        start(world, running, phase, now);
    }
}

fn settled(world: &World, running: &Running, now: f64) -> bool {
    now >= running.until
        && running.watching.iter().all(|watch| match *watch {
            Watch::Lanes(entity, mask) => !lanes_moving(world, entity, mask, now),
            Watch::Color(entity, prop) => world
                .get::<Motion>(entity)
                .is_none_or(|m| m.colors[prop.index()].is_none()),
        })
}

fn lanes_moving(world: &World, entity: Entity, mask: u32, now: f64) -> bool {
    let Some(motion) = world.get::<Motion>(entity) else {
        return false;
    };
    motion
        .lanes
        .iter()
        .enumerate()
        .any(|(lane, l)| mask & (1 << lane) != 0 && l.is_moving(now))
        || motion.scripts.iter().any(|s| mask & (1 << s.lane) != 0)
}

fn mask(lanes: &[usize]) -> u32 {
    lanes.iter().fold(0, |m, &lane| m | (1 << lane))
}

/// Lanes now moving or scripted on `entity`.
fn moving_mask(world: &World, entity: Entity, now: f64) -> u32 {
    world.get::<Motion>(entity).map_or(0, |motion| {
        let lanes = motion
            .lanes
            .iter()
            .enumerate()
            .filter(|(_, l)| l.is_moving(now))
            .fold(0, |m, (lane, _)| m | (1 << lane));
        motion.scripts.iter().fold(lanes, |m, s| m | (1 << s.lane))
    })
}

fn start(world: &mut World, running: &mut Running, phase: Vec<Step>, now: f64) {
    let reduced = settings(world).reduced_motion;
    running.watching.clear();
    running.until = now;
    for step in phase {
        match step {
            Step::Animate {
                entity,
                prop,
                target,
                anim,
            } => {
                animate(world, entity, prop, target, anim);
                running
                    .watching
                    .push(Watch::Lanes(entity, mask(prop.lanes())));
            }
            Step::Color {
                entity,
                prop,
                target,
                anim,
            } => {
                animate_color(world, entity, prop, target, anim);
                running.watching.push(Watch::Color(entity, prop));
            }
            Step::Play {
                entity,
                prop,
                track,
            } => {
                play(world, entity, prop, &track);
                running
                    .watching
                    .push(Watch::Lanes(entity, mask(prop.lanes())));
            }
            Step::Enter { entity, transition } => {
                enter(world, entity, transition);
                let lanes = moving_mask(world, entity, now);
                running.watching.push(Watch::Lanes(entity, lanes));
            }
            Step::Exit { entity, transition } => {
                exit(world, entity, transition);
                let lanes = moving_mask(world, entity, now);
                running.watching.push(Watch::Lanes(entity, lanes));
            }
            Step::Wait(seconds) => {
                if !reduced && seconds.is_finite() && seconds > 0.0 {
                    running.until = running.until.max(now + f64::from(seconds));
                }
            }
        }
    }
}
