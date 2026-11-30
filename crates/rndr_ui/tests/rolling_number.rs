//! `RollingNumber`: digits roll to a new value, rightmost first.
use std::time::Duration;

use rndr_core::motion::{self, MotionSettings};
use rndr_core::*;
use rndr_ui::*;

fn setup() -> (Sim, Entity) {
    let mut sim = Sim::new();
    sim.app.add_plugin(UiPlugin);
    sim.world().insert_resource(Viewport::new(400., 200.));
    let host = sim.world().spawn((Layout {
        width: Size::Fill,
        height: Size::Fill,
        ..Layout::column()
    },));
    (sim, host)
}

fn mount(sim: &mut Sim, host: Entity, text: &str) -> RollingNumberHandle {
    let h = RollingNumber::mount(sim.world(), host, UiId(1), text, Typography::Title).unwrap();
    sim.update();
    sim.update();
    h
}

/// Digit ports, left to right: a cell without a label scrolls one column.
fn columns(w: &World, root: Entity) -> Vec<Entity> {
    children_of(w, root)
        .into_iter()
        .filter(|c| !w.has::<Label>(*c))
        .collect()
}

fn line(w: &World, root: Entity) -> f32 {
    let cell = children_of(w, root)
        .into_iter()
        .find(|c| !w.has::<Label>(*c))
        .unwrap();
    w.get::<Rect>(cell).unwrap().h
}

/// Presented offset of a digit port: `-figure * line` at rest.
fn y(w: &World, port: Entity) -> f32 {
    w.get::<Scroll>(port).unwrap().offset[1]
}

fn settle(sim: &mut Sim) {
    for _ in 0..4 {
        sim.advance(Duration::from_millis(500));
        sim.update();
    }
}

#[test]
fn first_mount_shows_the_value_without_rolling_and_reads_as_one_label() {
    let (mut sim, host) = setup();
    let h = mount(&mut sim, host, "1,284");
    sim.update();
    let w = sim.app.world();
    assert_eq!(h.digits(w).unwrap(), vec![1, 2, 8, 4]);
    assert!(!motion::animating(w), "nothing rolls on first mount");
    for port in columns(w, h.root) {
        assert!(
            !w.has::<ScrollIndicator>(port),
            "digit ports draw no indicator"
        );
    }
    let line = line(w, h.root);
    assert!(line > 10.0, "a cell is one line tall: {line}");
    let cols = columns(w, h.root);
    for (col, d) in cols.iter().zip([1.0, 2.0, 8.0, 4.0]) {
        assert_eq!(y(w, *col), -d * line);
    }
    // One accessible label carrying the value; the digit columns are silent.
    let tree = access_tree(w);
    let named: Vec<_> = tree.nodes.iter().filter(|n| n.name == "1,284").collect();
    assert_eq!(named.len(), 1);
    assert!(!tree.nodes.iter().any(|n| n.name == "7"));
    assert_eq!(
        RollingNumber::mount(sim.world(), host, UiId(2), "  ", Typography::Title).err(),
        Some(UiError::InvalidProps)
    );
}

#[test]
fn a_new_value_rolls_rightmost_digit_first_then_settles() {
    let (mut sim, host) = setup();
    let h = mount(&mut sim, host, "18");
    sim.update();
    mount(&mut sim, host, "27");
    sim.advance(Duration::from_millis(20));
    sim.update();
    let w = sim.app.world();
    let line = line(w, h.root);
    let cols = columns(w, h.root);
    // The units column (8 → 7) has started; the tens column (1 → 2) still
    // waits its stagger step.
    assert!(
        y(w, cols[1]) > -8.0 * line && y(w, cols[1]) < -7.0 * line,
        "units moving"
    );
    assert_eq!(y(w, cols[0]), -line, "tens waiting");
    settle(&mut sim);
    let w = sim.app.world();
    assert_eq!(y(w, cols[0]), -2.0 * line);
    assert_eq!(y(w, cols[1]), -7.0 * line);
    assert_eq!(
        w.get::<Semantics>(h.root).unwrap().name.as_deref(),
        Some("27")
    );
}

#[test]
fn a_wider_value_rolls_each_place_from_what_it_showed() {
    let (mut sim, host) = setup();
    let h = mount(&mut sim, host, "999");
    sim.update();
    mount(&mut sim, host, "1,000");
    sim.update();
    let w = sim.app.world();
    let line = line(w, h.root);
    let cols = columns(w, h.root);
    assert_eq!(cols.len(), 4);
    // The three places that showed 9 start there; the new thousands place
    // starts on its own figure.
    for col in &cols[1..] {
        let v = y(w, *col);
        assert!(v < -5.0 * line, "rolls from 9: {v}");
    }
    assert_eq!(y(w, cols[0]), -line);
    settle(&mut sim);
    let w = sim.app.world();
    for col in &cols[1..] {
        assert_eq!(y(w, *col), 0.0);
    }
}

#[test]
fn reduced_motion_snaps_to_the_value() {
    let (mut sim, host) = setup();
    sim.world().insert_resource(MotionSettings {
        reduced_motion: true,
        ..Default::default()
    });
    let h = mount(&mut sim, host, "40");
    sim.update();
    mount(&mut sim, host, "73");
    sim.update();
    let w = sim.app.world();
    let line = line(w, h.root);
    let cols = columns(w, h.root);
    assert_eq!(y(w, cols[0]), -7.0 * line);
    assert_eq!(y(w, cols[1]), -3.0 * line);
    h.destroy(sim.world()).unwrap();
    assert!(!sim.app.world().is_alive(h.root));
}
