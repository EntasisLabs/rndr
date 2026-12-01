//! Draggable: follow, stretch, throw, snap, catch, keyboard, assistive
//! value, reduced motion, and scroll leaving its presses alone.
use std::time::Duration;

use rndr_core::light::Elevation;
use rndr_core::motion::{self, MotionSettings, Prop};
use rndr_core::physics::{
    self, DragAxis, DragReleased, DragSettled, DragStarted, Draggable, DRAG_SLOP,
};
use rndr_core::*;

fn sheet() -> Draggable {
    Draggable::new()
        .axis(DragAxis::Y)
        .bounds([0.0, 0.0], [0.0, 300.0])
        .snaps([[0.0, 0.0], [0.0, 150.0], [0.0, 300.0]])
        .lift(12.0)
}

fn sim(drag: Draggable) -> (Sim, Entity) {
    let mut sim = Sim::new();
    sim.world().insert_resource(Viewport::new(400.0, 600.0));
    let root = sim.world().spawn((Layout {
        width: Size::Fill,
        height: Size::Fill,
        ..Layout::column()
    },));
    let e = sim.world().spawn((
        Layout {
            width: Size::Px(200.0),
            height: Size::Px(100.0),
            ..Layout::column()
        },
        Elevation(2.0),
        drag,
    ));
    set_parent(sim.world(), e, root);
    sim.update();
    (sim, e)
}

/// One frame with the pointer at `at`, 16 ms after the last.
fn frame(sim: &mut Sim, at: [f32; 2], pressed: bool, down: bool) {
    let input = sim.world().resource_mut::<Input>().unwrap();
    input.pointer.position = at;
    input.pointer.pressed = pressed;
    input.pointer.down = down;
    input.pointer.released = !down && !pressed;
    sim.advance(Duration::from_millis(16));
    sim.update();
}

fn y(sim: &mut Sim, e: Entity) -> f32 {
    motion::value(sim.world(), e, Prop::Y).unwrap_or(0.0)
}

/// Press at `from`, move `dy` per frame for `frames`, then let go.
fn throw(sim: &mut Sim, from: [f32; 2], dy: f32, frames: usize) {
    frame(sim, from, true, true);
    let mut at = from;
    for _ in 0..frames {
        at[1] += dy;
        frame(sim, at, false, true);
    }
    frame(sim, at, false, false);
}

fn settle(sim: &mut Sim) -> Vec<DragSettled> {
    let mut seen = Vec::new();
    for _ in 0..120 {
        sim.advance(Duration::from_millis(16));
        sim.update();
        seen.extend(events::<DragSettled>(sim.world()).iter().copied());
        if !motion::animating(sim.world()) && !seen.is_empty() {
            break;
        }
    }
    seen
}

#[test]
fn a_drag_follows_the_pointer_after_the_slop_and_lifts() {
    let (mut s, e) = sim(sheet());
    frame(&mut s, [50.0, 50.0], true, true);
    frame(&mut s, [50.0, 50.0 + DRAG_SLOP * 0.5], false, true);
    assert!(!physics::is_dragging(s.world(), e), "inside the slop");
    frame(&mut s, [50.0, 90.0], false, true);
    assert!(physics::is_dragging(s.world(), e));
    assert!(events::<DragStarted>(s.world()).contains(&DragStarted { entity: e }));
    assert_eq!(y(&mut s, e), 40.0, "1:1 with the pointer");
    assert_eq!(
        motion::value(s.world(), e, Prop::X),
        Some(0.0),
        "vertical only"
    );
    for _ in 0..20 {
        frame(&mut s, [50.0, 90.0], false, true);
    }
    assert_eq!(
        s.world().get::<Elevation>(e).unwrap().points(),
        14.0,
        "lifted"
    );
}

#[test]
fn a_release_after_a_pause_lands_on_the_nearest_snap_and_settles() {
    let (mut s, e) = sim(sheet());
    frame(&mut s, [50.0, 50.0], true, true);
    for step in 1..=12 {
        frame(&mut s, [50.0, 50.0 + step as f32 * 10.0], false, true);
    }
    // Stand still past the stop gap, then let go: no fling.
    for _ in 0..4 {
        frame(&mut s, [50.0, 170.0], false, true);
    }
    frame(&mut s, [50.0, 170.0], false, false);
    let released = events::<DragReleased>(s.world()).to_vec();
    assert_eq!(released.len(), 1);
    assert_eq!(released[0].velocity, [0.0, 0.0]);
    assert_eq!(released[0].snap, Some(1), "{released:?}");
    let settled = settle(&mut s);
    assert!((y(&mut s, e) - 150.0).abs() < 0.5);
    assert_eq!(physics::snap_index(s.world(), e), Some(1));
    assert!(
        settled.contains(&DragSettled {
            entity: e,
            snap: Some(1)
        }),
        "{settled:?}"
    );
    assert_eq!(
        s.world().get::<Elevation>(e).unwrap().points(),
        2.0,
        "set down"
    );
}

#[test]
fn a_fast_flick_carries_to_the_far_snap() {
    let (mut s, e) = sim(sheet());
    throw(&mut s, [50.0, 50.0], 12.0, 5);
    let released = events::<DragReleased>(s.world()).to_vec();
    assert_eq!(released[0].snap, Some(2), "{released:?}");
    assert!(released[0].velocity[1] > 500.0);
    settle(&mut s);
    assert!((y(&mut s, e) - 300.0).abs() < 0.5);
}

#[test]
fn past_the_bounds_a_drag_stretches_and_lands_inside() {
    let (mut s, e) = sim(sheet());
    frame(&mut s, [50.0, 50.0], true, true);
    frame(&mut s, [50.0, 40.0], false, true);
    frame(&mut s, [50.0, -50.0], false, true);
    let shown = y(&mut s, e);
    assert!(
        shown < 0.0 && shown > -100.0,
        "stretched less than dragged: {shown}"
    );
    for _ in 0..10 {
        frame(&mut s, [50.0, -50.0], false, true);
    }
    frame(&mut s, [50.0, -50.0], false, false);
    settle(&mut s);
    assert!(y(&mut s, e).abs() < 0.5);
    assert_eq!(physics::snap_index(s.world(), e), Some(0));
}

#[test]
fn a_rigid_drag_stops_at_the_bounds() {
    let (mut s, e) = sim(sheet().rigid());
    frame(&mut s, [50.0, 50.0], true, true);
    frame(&mut s, [50.0, -50.0], false, true);
    assert_eq!(y(&mut s, e), 0.0);
}

#[test]
fn a_press_catches_a_throw_where_it_is_drawn() {
    let (mut s, e) = sim(sheet());
    throw(&mut s, [50.0, 50.0], 12.0, 5);
    for _ in 0..4 {
        frame(&mut s, [300.0, 500.0], false, false);
    }
    let mid = y(&mut s, e);
    assert!(mid > 60.0 && mid < 295.0, "in flight: {mid}");
    // The sheet is drawn at `mid`; press on it there.
    frame(&mut s, [50.0, 50.0 + mid], true, true);
    let caught = y(&mut s, e);
    for _ in 0..5 {
        frame(&mut s, [50.0, 50.0 + mid], false, true);
    }
    assert!((y(&mut s, e) - caught).abs() < 0.01, "held still");
}

#[test]
fn snap_to_and_the_keyboard_step_between_snaps() {
    let (mut s, e) = sim(sheet());
    s.world().insert(e, Focusable);
    s.update();
    assert!(physics::snap_to(s.world(), e, 2));
    assert!(!physics::snap_to(s.world(), e, 9));
    settle(&mut s);
    assert!((y(&mut s, e) - 300.0).abs() < 0.5);
    let nav = s.world().get::<KeyNavigation>(e).unwrap().0;
    let up = KeyEvent::named(NamedKey::ArrowUp, Modifiers::default());
    assert!(nav(s.world(), e, &up));
    assert_eq!(physics::snap_index(s.world(), e), Some(1));
    let home = KeyEvent::named(NamedKey::Home, Modifiers::default());
    assert!(nav(s.world(), e, &home));
    settle(&mut s);
    assert!(y(&mut s, e).abs() < 0.5);
}

#[test]
fn the_snap_point_is_published_and_can_be_set() {
    let (mut s, e) = sim(sheet());
    let access = *s.world().get::<NumericAccess>(e).unwrap();
    assert_eq!((access.value, access.min, access.max), (0.0, 0.0, 2.0));
    assert!(!access.horizontal);
    send(
        s.world(),
        NumericAccessSet {
            entity: e,
            value: 2.0,
        },
    );
    s.update();
    assert_eq!(physics::snap_index(s.world(), e), Some(2));
    assert_eq!(s.world().get::<NumericAccess>(e).unwrap().value, 2.0);
}

#[test]
fn reduced_motion_lands_at_once() {
    let (mut s, e) = sim(sheet());
    s.world().insert_resource(MotionSettings {
        reduced_motion: true,
        ..Default::default()
    });
    throw(&mut s, [50.0, 50.0], 12.0, 5);
    frame(&mut s, [300.0, 500.0], false, false);
    assert_eq!(y(&mut s, e), 300.0);
}

#[test]
fn scrolling_leaves_a_press_on_a_draggable_alone() {
    let mut s = Sim::new();
    s.app.add_system(Schedule::Update, apply_scroll);
    s.world().insert_resource(Viewport::new(400.0, 300.0));
    let port = s.world().spawn((
        Layout {
            width: Size::Fill,
            height: Size::Px(300.0),
            ..Layout::column()
        },
        Scroll::default(),
    ));
    let e = s.world().spawn((
        Layout {
            width: Size::Px(200.0),
            height: Size::Px(100.0),
            ..Layout::column()
        },
        sheet(),
    ));
    let tall = s.world().spawn((Layout {
        width: Size::Px(10.0),
        height: Size::Px(900.0),
        ..Layout::column()
    },));
    set_parent(s.world(), e, port);
    set_parent(s.world(), tall, port);
    s.update();
    frame(&mut s, [50.0, 50.0], true, true);
    frame(&mut s, [50.0, 20.0], false, true);
    frame(&mut s, [50.0, 10.0], false, true);
    assert_eq!(s.world().get::<Scroll>(port).unwrap().offset, [0.0, 0.0]);
    assert!(physics::is_dragging(s.world(), e));
}
