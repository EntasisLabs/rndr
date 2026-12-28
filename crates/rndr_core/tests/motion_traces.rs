//! Motion traces: how springs, tweens, sequences, throws, coasts and
//! contacts move over time, sampled every 16 ms under a manual clock and
//! compared with checked-in traces in `tests/motion_traces/`.
//!
//! A change to how motion feels shows up here as a diff, even when every
//! end state is still right. After an intended change, regenerate with
//! `RNDR_UPDATE_TRACES=1 cargo test -p rndr_core --test all motion_traces::`
//! and review the diff of the trace files like any other change.
use std::path::PathBuf;
use std::time::Duration;

use rndr_core::motion::{self, Curve, Easing, Prop, Sequence, Spring, Step};
use rndr_core::physics::{self, Body, Collider, DragAxis, Draggable, Walls};
use rndr_core::*;

/// Largest difference allowed per sample, in points (or opacity units).
/// Loose enough for float differences between platforms, tight enough that
/// a changed curve, duration or bounce fails.
const TOLERANCE: f32 = 0.05;
const STEP_MS: u64 = 16;

fn sim() -> (Sim, Entity) {
    let mut sim = Sim::new();
    sim.world().insert_resource(Viewport::new(800.0, 600.0));
    let root = sim.world().spawn((Layout {
        width: Size::Fill,
        height: Size::Fill,
        ..Layout::column()
    },));
    (sim, root)
}

fn node(sim: &mut Sim, parent: Entity, at: [f32; 2], size: f32) -> Entity {
    let e = sim.world().spawn((
        Layout {
            width: Size::Px(size),
            height: Size::Px(size),
            ..Layout::column()
        },
        Absolute {
            left: Some(at[0]),
            top: Some(at[1]),
            ..Absolute::default()
        },
        Radius(size * 0.5),
    ));
    set_parent(sim.world(), e, parent);
    e
}

/// Sample `columns` every frame for `frames` frames.
fn record(
    sim: &mut Sim,
    frames: usize,
    columns: &[(&str, Entity, Prop)],
    mut each: impl FnMut(&mut Sim, usize),
) -> String {
    let mut out = String::from("ms");
    for (name, ..) in columns {
        out.push('\t');
        out.push_str(name);
    }
    out.push('\n');
    for frame in 0..frames {
        each(sim, frame);
        sim.advance(Duration::from_millis(STEP_MS));
        sim.update();
        out.push_str(&format!("{}", (frame as u64 + 1) * STEP_MS));
        for &(_, e, prop) in columns {
            let v = motion::value(sim.world(), e, prop).unwrap_or(0.0);
            out.push_str(&format!("\t{v:.3}"));
        }
        out.push('\n');
    }
    out
}

fn check(name: &str, trace: &str) {
    let path: PathBuf = [env!("CARGO_MANIFEST_DIR"), "tests", "motion_traces"]
        .iter()
        .collect::<PathBuf>()
        .join(format!("{name}.tsv"));
    if std::env::var_os("RNDR_UPDATE_TRACES").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, trace).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!(
            "missing trace {}; record it with RNDR_UPDATE_TRACES=1",
            path.display()
        )
    });
    let rows = |s: &str| -> Vec<Vec<String>> {
        s.lines()
            .map(|l| l.split('\t').map(str::to_owned).collect())
            .collect()
    };
    let (want, got) = (rows(&want), rows(trace));
    assert_eq!(want.len(), got.len(), "{name}: trace length changed");
    assert_eq!(want[0], got[0], "{name}: columns changed");
    for (w, g) in want.iter().zip(&got).skip(1) {
        for (c, (a, b)) in w.iter().zip(g).enumerate().skip(1) {
            let (a, b): (f32, f32) = (a.parse().unwrap(), b.parse().unwrap());
            assert!(
                (a - b).abs() <= TOLERANCE,
                "{name}: at {} ms, {} was {a}, now {b}",
                g[0],
                want[0][c]
            );
        }
    }
}

#[test]
fn spring_and_tween() {
    let (mut s, root) = sim();
    let a = node(&mut s, root, [0.0, 0.0], 40.0);
    let b = node(&mut s, root, [0.0, 60.0], 40.0);
    s.update();
    motion::animate(s.world(), a, Prop::X, 200.0, Curve::spring(0.5, 0.3));
    motion::animate(
        s.world(),
        b,
        Prop::X,
        200.0,
        Curve::tween(0.4, Easing::EaseInOut),
    );
    let t = record(
        &mut s,
        50,
        &[("spring_x", a, Prop::X), ("tween_x", b, Prop::X)],
        |_, _| {},
    );
    check("spring_and_tween", &t);
}

#[test]
fn retargeted_spring_keeps_its_speed() {
    let (mut s, root) = sim();
    let a = node(&mut s, root, [0.0, 0.0], 40.0);
    s.update();
    motion::animate(s.world(), a, Prop::X, 300.0, Spring::new(0.5, 0.0));
    let t = record(&mut s, 50, &[("x", a, Prop::X)], |s, frame| {
        if frame == 10 {
            motion::animate(s.world(), a, Prop::X, 0.0, Spring::new(0.5, 0.0));
        }
    });
    check("retargeted_spring", &t);
}

#[test]
fn sequence_wave() {
    let (mut s, root) = sim();
    let cards: Vec<Entity> = (0..3)
        .map(|i| node(&mut s, root, [i as f32 * 60.0, 0.0], 40.0))
        .collect();
    s.update();
    let lift = Curve::spring(0.3, 0.1);
    let mut seq = Sequence::new();
    for (i, &c) in cards.iter().enumerate() {
        seq = seq.then(Step::animate(c, Prop::Y, -20.0, lift));
        if i > 0 {
            seq = seq.with(Step::animate(cards[i - 1], Prop::Y, 0.0, lift));
        }
    }
    let last = *cards.last().unwrap();
    motion::sequence(s.world(), seq.then(Step::animate(last, Prop::Y, 0.0, lift)));
    let t = record(
        &mut s,
        110,
        &[
            ("one_y", cards[0], Prop::Y),
            ("two_y", cards[1], Prop::Y),
            ("three_y", cards[2], Prop::Y),
        ],
        |_, _| {},
    );
    check("sequence_wave", &t);
}

#[test]
fn flick_onto_a_snap_point() {
    let (mut s, root) = sim();
    let sheet = node(&mut s, root, [0.0, 0.0], 100.0);
    s.world().insert(
        sheet,
        Draggable::new()
            .axis(DragAxis::Y)
            .bounds([0.0, 0.0], [0.0, 400.0])
            .snaps([[0.0, 0.0], [0.0, 200.0], [0.0, 400.0]]),
    );
    s.update();
    // Press, drag down 12 points a frame for five frames, let go.
    let t = record(&mut s, 70, &[("sheet_y", sheet, Prop::Y)], |s, frame| {
        let input = s.world().resource_mut::<Input>().unwrap();
        let y = 50.0 + (frame.min(6) as f32) * 12.0;
        input.pointer.position = [50.0, y];
        input.pointer.pressed = frame == 0;
        input.pointer.down = frame < 6;
        input.pointer.released = frame == 6;
    });
    check("flick_onto_snap", &t);
}

#[test]
fn coast_and_bounce() {
    let (mut s, root) = sim();
    let puck = node(&mut s, root, [0.0, 0.0], 40.0);
    s.world().insert(
        puck,
        Body::new()
            .bounds([0.0, 0.0], [300.0, 300.0])
            .walls(Walls::Bounce(0.6)),
    );
    s.update();
    physics::impulse(s.world(), puck, [1800.0, 700.0]);
    let t = record(
        &mut s,
        150,
        &[("x", puck, Prop::X), ("y", puck, Prop::Y)],
        |_, _| {},
    );
    check("coast_and_bounce", &t);
}

#[test]
fn contact_between_bodies() {
    let (mut s, root) = sim();
    let a = node(&mut s, root, [0.0, 100.0], 40.0);
    let b = node(&mut s, root, [150.0, 110.0], 40.0);
    for e in [a, b] {
        s.world().insert(e, Body::new());
        s.world().insert(e, Collider::new().restitution(0.8));
    }
    s.update();
    physics::impulse(s.world(), a, [900.0, 0.0]);
    let t = record(
        &mut s,
        90,
        &[
            ("a_x", a, Prop::X),
            ("a_y", a, Prop::Y),
            ("b_x", b, Prop::X),
            ("b_y", b, Prop::Y),
        ],
        |_, _| {},
    );
    check("contact_between_bodies", &t);
}

#[test]
fn stagger_enter() {
    let (mut s, root) = sim();
    let rows: Vec<Entity> = (0..4)
        .map(|i| node(&mut s, root, [0.0, i as f32 * 50.0], 40.0))
        .collect();
    s.update();
    motion::stagger_enter(
        s.world(),
        &rows,
        motion::Transition::fade().with_anim(Curve::tween(0.25, Easing::EaseOut).into()),
        motion::Stagger::new(0.06),
    );
    let columns: Vec<(&str, Entity, Prop)> = ["r0", "r1", "r2", "r3"]
        .into_iter()
        .zip(&rows)
        .map(|(n, &e)| (n, e, Prop::Opacity))
        .collect();
    let t = record(&mut s, 40, &columns, |_, _| {});
    check("stagger_enter", &t);
}

#[test]
fn gravity_and_a_tether() {
    use rndr_core::physics::{Anchor, Gravity, Tether};
    let (mut s, root) = sim();
    let ball = node(&mut s, root, [0.0, 0.0], 40.0);
    s.world().insert(
        ball,
        Body::new()
            .bounds([0.0, 0.0], [0.0, 400.0])
            .walls(Walls::Bounce(0.5)),
    );
    s.world().insert(ball, Gravity::down(2000.0));
    let swing = node(&mut s, root, [200.0, 0.0], 40.0);
    s.world().insert(swing, Body::new());
    s.world()
        .insert(swing, Tether::new(Anchor::Point([-120.0, 0.0]), 60.0));
    s.update();
    let t = record(
        &mut s,
        120,
        &[
            ("ball_y", ball, Prop::Y),
            ("swing_x", swing, Prop::X),
            ("swing_y", swing, Prop::Y),
        ],
        |_, _| {},
    );
    check("gravity_and_tether", &t);
}
