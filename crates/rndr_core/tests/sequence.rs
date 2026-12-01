//! Sequences: phases start when the one before settles, chain the same
//! property, wait, finish with an event, cancel, and collapse under reduced
//! motion.
use std::time::Duration;

use rndr_core::motion::{
    self, Curve, Easing, MotionSettings, Prop, Sequence, SequenceFinished, Step, Transition,
};
use rndr_core::*;

fn sim() -> (Sim, Entity, Entity) {
    let mut sim = Sim::new();
    sim.world().insert_resource(Viewport::new(400.0, 300.0));
    let root = sim.world().spawn((Layout::column(),));
    let mut card = || {
        let e = sim.world().spawn((Layout {
            width: Size::Px(80.0),
            height: Size::Px(40.0),
            ..Layout::column()
        },));
        set_parent(sim.world(), e, root);
        e
    };
    let (a, b) = (card(), card());
    sim.update();
    (sim, a, b)
}

fn step(sim: &mut Sim, ms: u64) {
    sim.advance(Duration::from_millis(ms));
    sim.update();
}

fn linear(seconds: f32) -> motion::Anim {
    Curve::tween(seconds, Easing::Linear).into()
}

fn x(sim: &mut Sim, e: Entity) -> f32 {
    sim.world()
        .get::<Transform>(e)
        .map_or(0.0, |t| t.translate[0])
}

fn finished(sim: &mut Sim) -> Vec<SequenceFinished> {
    events::<SequenceFinished>(sim.world()).to_vec()
}

#[test]
fn a_phase_starts_once_the_one_before_settles() {
    let (mut s, a, b) = sim();
    motion::sequence(
        s.world(),
        Sequence::new()
            .then(Step::animate(a, Prop::X, 100.0, linear(0.2)))
            .then(Step::animate(b, Prop::X, 50.0, linear(0.2))),
    );
    s.update();
    step(&mut s, 100);
    assert!(x(&mut s, a) > 30.0, "a moves first");
    assert_eq!(x(&mut s, b), 0.0, "b waits");
    step(&mut s, 120);
    assert_eq!(x(&mut s, a), 100.0);
    step(&mut s, 100);
    let mid = x(&mut s, b);
    assert!(mid > 0.0 && mid < 50.0, "b is under way: {mid}");
    step(&mut s, 200);
    assert_eq!(x(&mut s, b), 50.0);
}

#[test]
fn with_runs_steps_together_and_the_same_property_chains() {
    let (mut s, a, b) = sim();
    motion::sequence(
        s.world(),
        Sequence::new()
            .then(Step::animate(a, Prop::X, 100.0, linear(0.2)))
            .with(Step::animate(b, Prop::X, 100.0, linear(0.2)))
            .then(Step::animate(a, Prop::X, 0.0, linear(0.2))),
    );
    s.update();
    step(&mut s, 100);
    assert_eq!(x(&mut s, a), x(&mut s, b), "together");
    step(&mut s, 110);
    assert_eq!(x(&mut s, a), 100.0, "reaches the first target");
    step(&mut s, 300);
    assert_eq!(x(&mut s, a), 0.0, "then returns");
    assert_eq!(x(&mut s, b), 100.0);
}

#[test]
fn wait_holds_the_next_phase_and_finishing_sends_an_event() {
    let (mut s, a, _) = sim();
    let id = motion::sequence(
        s.world(),
        Sequence::new()
            .wait(0.5)
            .then(Step::animate(a, Prop::X, 10.0, Curve::Instant)),
    );
    s.update();
    assert!(motion::animating(s.world()), "a wait keeps frames coming");
    step(&mut s, 300);
    assert_eq!(x(&mut s, a), 0.0);
    assert!(motion::is_sequencing(s.world(), id));
    step(&mut s, 300);
    assert_eq!(x(&mut s, a), 10.0);
    let mut seen = finished(&mut s);
    step(&mut s, 16);
    seen.extend(finished(&mut s));
    assert!(seen.contains(&SequenceFinished { id }), "{seen:?}");
    assert!(!motion::is_sequencing(s.world(), id));
}

#[test]
fn cancel_keeps_the_running_phase_and_drops_the_rest() {
    let (mut s, a, b) = sim();
    let id = motion::sequence(
        s.world(),
        Sequence::new()
            .then(Step::animate(a, Prop::X, 100.0, linear(0.2)))
            .then(Step::animate(b, Prop::X, 100.0, linear(0.2))),
    );
    s.update();
    step(&mut s, 100);
    assert!(motion::cancel_sequence(s.world(), id));
    assert!(!motion::cancel_sequence(s.world(), id), "already gone");
    step(&mut s, 400);
    assert_eq!(x(&mut s, a), 100.0, "the running motion finishes");
    assert_eq!(x(&mut s, b), 0.0, "the next phase never starts");
}

#[test]
fn an_exit_phase_ends_when_the_entity_is_gone() {
    let (mut s, a, b) = sim();
    motion::sequence(
        s.world(),
        Sequence::new()
            .then(Step::exit(a, Transition::fade().with_anim(linear(0.2))))
            .then(Step::animate(b, Prop::X, 30.0, Curve::Instant)),
    );
    s.update();
    step(&mut s, 100);
    assert!(s.world().is_alive(a));
    assert_eq!(x(&mut s, b), 0.0);
    step(&mut s, 200);
    step(&mut s, 16);
    assert!(!s.world().is_alive(a));
    assert_eq!(x(&mut s, b), 30.0);
}

#[test]
fn reduced_motion_skips_waits_and_lands_on_the_final_values() {
    let (mut s, a, b) = sim();
    s.world().insert_resource(MotionSettings {
        reduced_motion: true,
        ..Default::default()
    });
    let id = motion::sequence(
        s.world(),
        Sequence::new()
            .then(Step::animate(a, Prop::X, 100.0, linear(0.5)))
            .wait(2.0)
            .then(Step::animate(a, Prop::X, 20.0, linear(0.5)))
            .with(Step::animate(b, Prop::Y, 8.0, linear(0.5))),
    );
    for _ in 0..4 {
        step(&mut s, 16);
    }
    assert_eq!(x(&mut s, a), 20.0);
    assert_eq!(s.world().get::<Transform>(b).unwrap().translate[1], 8.0);
    assert!(!motion::is_sequencing(s.world(), id));
}
