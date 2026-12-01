//! Draggable: follow, stretch, throw, snap, catch, keyboard, assistive
//! value, reduced motion, and scroll leaving its presses alone.
use std::time::Duration;

use rndr_core::light::Elevation;
use rndr_core::motion::{self, MotionSettings, Prop};
use rndr_core::physics::{
    self, Body, BodyHit, BodySettled, DragAxis, DragReleased, DragSettled, DragStarted, Draggable,
    Walls, DRAG_SLOP,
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

fn body(b: Body) -> (Sim, Entity) {
    let mut sim = Sim::new();
    sim.world().insert_resource(Viewport::new(400.0, 400.0));
    let e = sim.world().spawn((
        Layout {
            width: Size::Px(40.0),
            height: Size::Px(40.0),
            ..Layout::column()
        },
        b,
    ));
    sim.update();
    (sim, e)
}

fn x(sim: &mut Sim, e: Entity) -> f32 {
    motion::value(sim.world(), e, Prop::X).unwrap_or(0.0)
}

/// Run until nothing moves; collect hits and the settle event.
fn coast_out(sim: &mut Sim) -> (Vec<BodyHit>, Vec<BodySettled>, Vec<f32>) {
    let (mut hits, mut settled, mut xs) = (Vec::new(), Vec::new(), Vec::new());
    for _ in 0..1200 {
        sim.advance(Duration::from_millis(16));
        sim.update();
        hits.extend(events::<BodyHit>(sim.world()).iter().copied());
        settled.extend(events::<BodySettled>(sim.world()).iter().copied());
        if !motion::animating(sim.world()) && !settled.is_empty() {
            break;
        }
    }
    let _ = &mut xs;
    (hits, settled, xs)
}

#[test]
fn an_unbounded_coast_rests_where_projection_says() {
    let (mut s, e) = body(Body::new());
    assert!(physics::impulse(s.world(), e, [800.0, -300.0]));
    s.update();
    assert!(physics::is_coasting(s.world(), e));
    assert!(motion::animating(s.world()), "a coast keeps frames coming");
    let (hits, settled, _) = coast_out(&mut s);
    assert!(hits.is_empty());
    let want = [
        physics::project(0.0, 800.0, motion::ScrollPhysics::NORMAL),
        physics::project(0.0, -300.0, motion::ScrollPhysics::NORMAL),
    ];
    let at = settled.last().expect("settled").offset;
    assert!(
        (at[0] - want[0]).abs() < 0.2 && (at[1] - want[1]).abs() < 0.2,
        "{at:?} vs {want:?}"
    );
    assert!(!physics::is_coasting(s.world(), e));
}

#[test]
fn a_bouncing_body_reverses_at_the_wall_and_ends_inside() {
    let (mut s, e) = body(
        Body::new()
            .bounds([0.0, 0.0], [100.0, 0.0])
            .walls(Walls::Bounce(0.5)),
    );
    physics::impulse(s.world(), e, [1500.0, 0.0]);
    let mut peak: f32 = 0.0;
    let mut reversed = false;
    let mut hits = Vec::new();
    for _ in 0..600 {
        s.advance(Duration::from_millis(16));
        s.update();
        hits.extend(events::<BodyHit>(s.world()).iter().copied());
        let now = x(&mut s, e);
        assert!((0.0..=100.0).contains(&now), "inside the walls: {now}");
        reversed |= now < peak - 1.0;
        peak = peak.max(now);
        if !physics::is_coasting(s.world(), e) {
            break;
        }
    }
    assert!(reversed, "came back off the wall");
    assert!(
        !hits.is_empty() && hits[0].axis == 0 && hits[0].speed > 100.0,
        "{hits:?}"
    );
    assert!(!physics::is_coasting(s.world(), e));
}

#[test]
fn a_stop_wall_holds_the_body_at_the_wall() {
    let (mut s, e) = body(
        Body::new()
            .bounds([0.0, 0.0], [100.0, 0.0])
            .walls(Walls::Stop),
    );
    physics::impulse(s.world(), e, [1500.0, 0.0]);
    let (hits, settled, _) = coast_out(&mut s);
    assert_eq!(hits.len(), 1);
    assert_eq!(settled.last().unwrap().offset[0], 100.0);
}

#[test]
fn a_spring_wall_overshoots_and_returns() {
    let spring = motion::Spring::new(0.4, 0.0);
    let (mut s, e) = body(
        Body::new()
            .bounds([0.0, 0.0], [100.0, 0.0])
            .walls(Walls::Spring(spring)),
    );
    physics::impulse(s.world(), e, [1500.0, 0.0]);
    let mut over: f32 = 0.0;
    let mut settled = Vec::new();
    for _ in 0..600 {
        s.advance(Duration::from_millis(16));
        s.update();
        over = over.max(x(&mut s, e));
        settled.extend(events::<BodySettled>(s.world()).iter().copied());
        if !settled.is_empty() {
            break;
        }
    }
    assert!(over > 100.5, "ran past the wall: {over}");
    assert!((x(&mut s, e) - 100.0).abs() < 0.5);
    assert!(
        (settled[0].offset[0] - 100.0).abs() < 0.5,
        "settled after the spring"
    );
}

#[test]
fn a_thrown_draggable_body_coasts_and_a_press_catches_it() {
    let mut s = Sim::new();
    s.world().insert_resource(Viewport::new(600.0, 600.0));
    let e = s.world().spawn((
        Layout {
            width: Size::Px(60.0),
            height: Size::Px(60.0),
            ..Layout::column()
        },
        Draggable::new(),
        Body::new().bounds([0.0, 0.0], [500.0, 500.0]),
    ));
    s.update();
    frame(&mut s, [30.0, 30.0], true, true);
    let mut at = [30.0, 30.0];
    for _ in 0..5 {
        at[0] += 15.0;
        at[1] += 10.0;
        frame(&mut s, at, false, true);
    }
    frame(&mut s, at, false, false);
    assert!(
        physics::is_coasting(s.world(), e),
        "a release starts a coast"
    );
    let v = physics::body_velocity(s.world(), e);
    assert!(v[0] > 300.0 && v[1] > 200.0, "{v:?}");
    for _ in 0..5 {
        frame(&mut s, [590.0, 590.0], false, false);
    }
    let now = [x(&mut s, e), motion::value(s.world(), e, Prop::Y).unwrap()];
    frame(&mut s, [now[0] + 30.0, now[1] + 30.0], true, true);
    assert!(!physics::is_coasting(s.world(), e), "caught");
    let held = x(&mut s, e);
    frame(&mut s, [now[0] + 30.0, now[1] + 30.0], false, true);
    assert_eq!(x(&mut s, e), held);
}

#[test]
fn a_body_does_not_coast_under_reduced_motion() {
    let (mut s, e) = body(Body::new());
    s.world().insert_resource(MotionSettings {
        reduced_motion: true,
        ..Default::default()
    });
    physics::impulse(s.world(), e, [800.0, 0.0]);
    s.advance(Duration::from_millis(100));
    s.update();
    assert!(!physics::is_coasting(s.world(), e));
    assert_eq!(x(&mut s, e), 0.0);
    let plain = s.world().spawn((Layout::column(),));
    assert!(
        !physics::impulse(s.world(), plain, [1.0, 0.0]),
        "needs a Body"
    );
}

mod contacts {
    use super::*;
    use rndr_core::physics::{BodyContact, Collider};

    const FREE: f32 = 0.99999;

    fn table() -> (Sim, Entity) {
        let mut s = Sim::new();
        s.world().insert_resource(Viewport::new(800.0, 400.0));
        let root = s.world().spawn((Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        },));
        (s, root)
    }

    fn puck(s: &mut Sim, parent: Entity, at: [f32; 2], collider: Collider, body: bool) -> Entity {
        let e = s.world().spawn((
            Layout {
                width: Size::Px(40.0),
                height: Size::Px(40.0),
                ..Layout::column()
            },
            Absolute {
                left: Some(at[0]),
                top: Some(at[1]),
                ..Absolute::default()
            },
            Radius(20.0),
            collider,
        ));
        if body {
            s.world().insert(e, Body::new().deceleration(FREE));
        }
        set_parent(s.world(), e, parent);
        e
    }

    fn run(s: &mut Sim, ms: u64) -> Vec<BodyContact> {
        let mut met = Vec::new();
        for _ in 0..ms / 16 {
            s.advance(Duration::from_millis(16));
            s.update();
            met.extend(events::<BodyContact>(s.world()).iter().copied());
        }
        met
    }

    #[test]
    fn an_elastic_head_on_hit_passes_the_speed_on() {
        let (mut s, root) = table();
        let a = puck(
            &mut s,
            root,
            [0.0, 100.0],
            Collider::new().restitution(1.0),
            true,
        );
        let b = puck(
            &mut s,
            root,
            [200.0, 100.0],
            Collider::new().restitution(1.0),
            true,
        );
        s.update();
        physics::impulse(s.world(), a, [600.0, 0.0]);
        let met = run(&mut s, 600);
        assert_eq!(met.len(), 1, "{met:?}");
        assert!((met[0].speed - 600.0).abs() < 5.0, "{met:?}");
        let va = physics::body_velocity(s.world(), a);
        let vb = physics::body_velocity(s.world(), b);
        assert!(va[0].abs() < 5.0, "the striker stops: {va:?}");
        assert!(
            (vb[0] - 600.0).abs() < 10.0,
            "the target takes the speed: {vb:?}"
        );
        // They never overlap.
        let gap = (x(&mut s, b) + 200.0) - x(&mut s, a);
        assert!(gap >= 39.9, "{gap}");
    }

    #[test]
    fn momentum_is_kept_by_mass() {
        let (mut s, root) = table();
        let light = puck(
            &mut s,
            root,
            [0.0, 100.0],
            Collider::new().mass(1.0).restitution(0.5),
            true,
        );
        let heavy = puck(
            &mut s,
            root,
            [200.0, 100.0],
            Collider::new().mass(3.0).restitution(0.5),
            true,
        );
        s.update();
        physics::impulse(s.world(), light, [800.0, 0.0]);
        run(&mut s, 400);
        let vl = physics::body_velocity(s.world(), light)[0];
        let vh = physics::body_velocity(s.world(), heavy)[0];
        let p = vl + 3.0 * vh;
        assert!((p - 800.0).abs() < 8.0, "momentum {p} ({vl}, {vh})");
        assert!(
            vh > vl,
            "the heavy one moves on faster than the light one: {vl} {vh}"
        );
    }

    #[test]
    fn a_fixed_obstacle_turns_a_body_back() {
        let (mut s, root) = table();
        let a = puck(
            &mut s,
            root,
            [0.0, 100.0],
            Collider::new().restitution(1.0),
            true,
        );
        let wall = puck(
            &mut s,
            root,
            [200.0, 100.0],
            Collider::new().restitution(1.0),
            false,
        );
        s.update();
        physics::impulse(s.world(), a, [600.0, 0.0]);
        run(&mut s, 600);
        assert!(physics::body_velocity(s.world(), a)[0] < -500.0);
        assert_eq!(
            motion::value(s.world(), wall, Prop::X).unwrap_or(0.0),
            0.0,
            "it doesn't move"
        );
    }

    #[test]
    fn colliders_under_different_parents_pass_through() {
        let (mut s, root) = table();
        let other = s.world().spawn((Layout::column(),));
        set_parent(s.world(), other, root);
        let a = puck(&mut s, root, [0.0, 100.0], Collider::new(), true);
        puck(&mut s, other, [200.0, 100.0], Collider::new(), true);
        s.update();
        physics::impulse(s.world(), a, [600.0, 0.0]);
        assert!(run(&mut s, 600).is_empty());
    }

    #[test]
    fn rectangles_separate_along_the_shallow_side() {
        let (mut s, root) = table();
        let a = puck(&mut s, root, [0.0, 100.0], Collider::new().rect(), true);
        let b = puck(&mut s, root, [30.0, 110.0], Collider::new().rect(), true);
        s.update();
        s.advance(Duration::from_millis(16));
        s.update();
        let (xa, xb) = (x(&mut s, a), x(&mut s, b) + 30.0);
        assert!(xb - xa >= 39.9, "pushed apart sideways: {xa} {xb}");
        assert_eq!(motion::value(s.world(), b, Prop::Y).unwrap_or(0.0), 0.0);
    }

    #[test]
    fn a_dragged_body_shoves_others_without_being_pushed_back() {
        let (mut s, root) = table();
        let a = puck(&mut s, root, [0.0, 100.0], Collider::new(), true);
        s.world().insert(a, Draggable::new());
        let b = puck(&mut s, root, [60.0, 100.0], Collider::new(), true);
        s.update();
        frame(&mut s, [20.0, 120.0], true, true);
        let mut at = [20.0, 120.0];
        for _ in 0..8 {
            at[0] += 10.0;
            frame(&mut s, at, false, true);
        }
        assert_eq!(
            x(&mut s, a),
            80.0,
            "the dragged puck stays under the pointer"
        );
        assert!(
            x(&mut s, b) + 60.0 - (x(&mut s, a)) >= 39.9,
            "the other was pushed ahead"
        );
    }
}

mod handoff {
    use super::*;

    /// A sheet at rest with tall scrolling content; open is 300 points up.
    fn sheet(open: bool) -> (Sim, Entity, Entity) {
        let mut s = Sim::new();
        s.app.add_system(Schedule::Update, apply_scroll);
        s.world().insert_resource(Viewport::new(400.0, 600.0));
        let root = s.world().spawn((Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        },));
        let sheet = s.world().spawn((
            Layout {
                width: Size::Px(400.0),
                height: Size::Px(400.0),
                ..Layout::column()
            },
            Absolute {
                left: Some(0.0),
                top: Some(300.0),
                ..Absolute::default()
            },
            Draggable::new()
                .axis(DragAxis::Y)
                .bounds([0.0, -300.0], [0.0, 0.0])
                .snaps([[0.0, 0.0], [0.0, -300.0]])
                .scroll_handoff(),
        ));
        set_parent(s.world(), sheet, root);
        let port = s.world().spawn((
            Layout {
                width: Size::Fill,
                height: Size::Fill,
                ..Layout::column()
            },
            Scroll::default(),
        ));
        set_parent(s.world(), port, sheet);
        let tall = s.world().spawn((Layout {
            width: Size::Fill,
            height: Size::Px(2000.0),
            ..Layout::column()
        },));
        set_parent(s.world(), tall, port);
        s.update();
        if open {
            motion::set(s.world(), sheet, Prop::Y, -300.0);
            s.update();
        }
        (s, sheet, port)
    }

    fn content(s: &mut Sim, port: Entity) -> f32 {
        s.world().get::<Scroll>(port).unwrap().offset[1]
    }

    /// Press at `y` and move by `dy` per frame.
    fn pull(s: &mut Sim, y: f32, dy: f32, frames: usize) -> f32 {
        frame(s, [200.0, y], true, true);
        let mut at = y;
        for _ in 0..frames {
            at += dy;
            frame(s, [200.0, at], false, true);
        }
        at
    }

    #[test]
    fn a_part_open_sheet_moves_before_its_content() {
        let (mut s, sheet, port) = sheet(false);
        pull(&mut s, 400.0, -20.0, 6);
        assert!(
            y(&mut s, sheet) < -90.0,
            "the sheet rose: {}",
            y(&mut s, sheet)
        );
        assert_eq!(content(&mut s, port), 0.0, "content stayed put");
    }

    #[test]
    fn a_fully_open_sheet_scrolls_its_content_when_pushed() {
        let (mut s, sheet, port) = sheet(true);
        pull(&mut s, 300.0, -20.0, 6);
        assert_eq!(y(&mut s, sheet), -300.0, "the sheet stayed open");
        assert!(content(&mut s, port) < -60.0, "content scrolled");
        assert!(!physics::is_dragging(s.world(), sheet));
    }

    #[test]
    fn pulling_down_scrolls_content_home_then_lowers_the_sheet() {
        let (mut s, sheet, port) = sheet(true);
        s.world().get_mut::<Scroll>(port).unwrap().offset[1] = -60.0;
        s.update();
        let at = pull(&mut s, 200.0, 15.0, 4);
        assert!(content(&mut s, port) > -60.0, "content came back first");
        assert_eq!(y(&mut s, sheet), -300.0);
        // Keep pulling: the content reaches its start and the sheet follows.
        let mut at = at;
        for _ in 0..12 {
            at += 15.0;
            frame(&mut s, [200.0, at], false, true);
        }
        assert!(content(&mut s, port) >= -0.5, "content at its start");
        assert!(
            physics::is_dragging(s.world(), sheet),
            "the sheet took over"
        );
        assert!(
            y(&mut s, sheet) > -300.0 + 30.0,
            "and moved down: {}",
            y(&mut s, sheet)
        );
    }

    #[test]
    fn pulling_content_already_at_its_start_lowers_the_sheet_at_once() {
        let (mut s, sheet, port) = sheet(true);
        pull(&mut s, 200.0, 20.0, 5);
        assert!(y(&mut s, sheet) > -300.0 + 60.0);
        assert_eq!(content(&mut s, port), 0.0);
    }
}

mod forces {
    use super::*;
    use rndr_core::physics::{Anchor, Gravity, Tether};

    fn y(s: &mut Sim, e: Entity) -> f32 {
        motion::value(s.world(), e, Prop::Y).unwrap_or(0.0)
    }

    fn run(s: &mut Sim, frames: usize) -> (Vec<BodyHit>, Vec<BodySettled>) {
        let (mut hits, mut settled) = (Vec::new(), Vec::new());
        for _ in 0..frames {
            s.advance(Duration::from_millis(16));
            s.update();
            hits.extend(events::<BodyHit>(s.world()).iter().copied());
            settled.extend(events::<BodySettled>(s.world()).iter().copied());
        }
        (hits, settled)
    }

    #[test]
    fn gravity_drops_a_body_that_bounces_to_rest_on_the_floor() {
        let (mut s, e) = body(
            Body::new()
                .bounds([0.0, 0.0], [0.0, 300.0])
                .walls(Walls::Bounce(0.5)),
        );
        s.world().insert(e, Gravity::down(2000.0));
        s.update();
        let (_, _) = run(&mut s, 10);
        let early = y(&mut s, e);
        // Falling, slower than free fall because of friction.
        let t: f32 = 10.0 * 0.016;
        assert!(
            early > 0.0 && early <= 0.5 * 2000.0 * t * t + 1.0,
            "{early}"
        );
        let (hits, settled) = run(&mut s, 300);
        assert!(hits.len() >= 2, "bounced: {hits:?}");
        assert!(
            settled.iter().any(|b| (b.offset[1] - 300.0).abs() < 0.5),
            "{settled:?}"
        );
        assert!(!physics::is_coasting(s.world(), e));
        assert_eq!(y(&mut s, e), 300.0);
    }

    #[test]
    fn a_supported_body_stays_asleep() {
        let (mut s, e) = body(Body::new().bounds([0.0, 0.0], [0.0, 300.0]));
        motion::set(s.world(), e, Prop::Y, 300.0);
        s.world().insert(e, Gravity::down(2000.0));
        run(&mut s, 5);
        assert!(!physics::is_coasting(s.world(), e));
    }

    #[test]
    fn a_tether_pulls_a_body_to_its_length_from_the_anchor() {
        let (mut s, e) = body(Body::new());
        s.world()
            .insert(e, Tether::new(Anchor::Point([0.0, -150.0]), 50.0));
        s.update();
        assert!(physics::is_coasting(s.world(), e), "woke up stretched");
        let (_, settled) = run(&mut s, 400);
        assert!(!settled.is_empty());
        assert!(
            (y(&mut s, e) + 100.0).abs() < 2.0,
            "rests 50 from the anchor: {}",
            y(&mut s, e)
        );
    }

    #[test]
    fn a_slack_rope_does_not_pull() {
        let (mut s, e) = body(Body::new());
        s.world()
            .insert(e, Tether::new(Anchor::Point([0.0, -100.0]), 200.0).rope());
        run(&mut s, 5);
        assert!(!physics::is_coasting(s.world(), e));
        assert_eq!(y(&mut s, e), 0.0);
    }

    #[test]
    fn a_body_tethered_to_an_entity_follows_it() {
        let (mut s, e) = body(Body::new());
        let pin = s.world().spawn((Layout {
            width: Size::Px(10.0),
            height: Size::Px(10.0),
            ..Layout::column()
        },));
        s.update();
        // Pin centre is at (5, 5); the body's at (20, 20).
        s.world().insert(e, Tether::new(Anchor::Entity(pin), 0.0));
        run(&mut s, 300);
        assert!((x(&mut s, e) + 15.0).abs() < 1.0 && (y(&mut s, e) + 15.0).abs() < 1.0);
        motion::set(s.world(), pin, Prop::X, 120.0);
        run(&mut s, 300);
        assert!(
            (x(&mut s, e) - 105.0).abs() < 1.0,
            "followed the pin: {}",
            x(&mut s, e)
        );
    }

    #[test]
    fn under_reduced_motion_forces_wait() {
        let (mut s, e) = body(Body::new().bounds([0.0, 0.0], [0.0, 300.0]));
        s.world().insert_resource(MotionSettings {
            reduced_motion: true,
            ..Default::default()
        });
        s.world().insert(e, Gravity::down(2000.0));
        run(&mut s, 5);
        assert_eq!(y(&mut s, e), 0.0);
    }
}

mod stacking {
    use super::*;
    use rndr_core::physics::{Collider, Gravity};

    fn tray() -> (Sim, Entity) {
        let mut s = Sim::new();
        s.world().insert_resource(Viewport::new(400.0, 400.0));
        let tray = s.world().spawn((Layout {
            width: Size::Px(340.0),
            height: Size::Px(340.0),
            ..Layout::column()
        },));
        (s, tray)
    }

    fn block(s: &mut Sim, tray: Entity, at: [f32; 2]) -> Entity {
        let e = s.world().spawn((
            Layout {
                width: Size::Px(40.0),
                height: Size::Px(40.0),
                ..Layout::column()
            },
            Absolute {
                left: Some(0.0),
                top: Some(0.0),
                ..Absolute::default()
            },
            Body::new()
                .bounds([0.0, 0.0], [300.0, 300.0])
                .walls(Walls::Bounce(0.3)),
            Gravity::down(2000.0),
            Collider::new().rect().restitution(0.2),
        ));
        set_parent(s.world(), e, tray);
        motion::set(s.world(), e, Prop::X, at[0]);
        motion::set(s.world(), e, Prop::Y, at[1]);
        e
    }

    fn y(s: &mut Sim, e: Entity) -> f32 {
        motion::value(s.world(), e, Prop::Y).unwrap_or(0.0)
    }

    fn run(s: &mut Sim, frames: usize) {
        for _ in 0..frames {
            s.advance(Duration::from_millis(16));
            s.update();
        }
    }

    #[test]
    fn a_block_comes_to_rest_on_another() {
        let (mut s, tray) = tray();
        let lower = block(&mut s, tray, [100.0, 300.0]);
        let upper = block(&mut s, tray, [105.0, 100.0]);
        s.update();
        run(&mut s, 240);
        assert!(
            (y(&mut s, lower) - 300.0).abs() < 1.0,
            "{}",
            y(&mut s, lower)
        );
        assert!(
            (y(&mut s, upper) - 260.0).abs() < 1.5,
            "on top: {}",
            y(&mut s, upper)
        );
        assert!(!physics::is_coasting(s.world(), upper));
        assert!(!physics::is_coasting(s.world(), lower));
        assert!(!motion::animating(s.world()), "asleep, so no more frames");
    }

    #[test]
    fn a_tower_of_three_stands_still() {
        let (mut s, tray) = tray();
        let blocks: Vec<Entity> = (0..3)
            .map(|i| {
                block(
                    &mut s,
                    tray,
                    [120.0 + i as f32 * 3.0, 300.0 - i as f32 * 60.0],
                )
            })
            .collect();
        s.update();
        run(&mut s, 300);
        let rest: Vec<f32> = blocks.iter().map(|&b| y(&mut s, b)).collect();
        for (i, r) in rest.iter().enumerate() {
            assert!((r - (300.0 - i as f32 * 40.0)).abs() < 2.0, "{rest:?}");
        }
        run(&mut s, 60);
        let later: Vec<f32> = blocks.iter().map(|&b| y(&mut s, b)).collect();
        assert_eq!(rest, later, "no jitter");
        assert!(!motion::animating(s.world()), "all asleep");
    }

    #[test]
    fn taking_the_lower_block_away_drops_the_upper() {
        let (mut s, tray) = tray();
        let lower = block(&mut s, tray, [100.0, 300.0]);
        let upper = block(&mut s, tray, [100.0, 200.0]);
        s.update();
        run(&mut s, 200);
        assert!((y(&mut s, upper) - 260.0).abs() < 1.5);
        despawn(s.world(), lower);
        run(&mut s, 200);
        assert!(
            (y(&mut s, upper) - 300.0).abs() < 1.0,
            "fell to the floor: {}",
            y(&mut s, upper)
        );
    }
}
