//! Turned entities are hit where they are drawn; turn and wipe transitions.
use std::f32::consts::{FRAC_PI_2, PI};
use std::time::Duration;

use rndr_core::filter::{Wipe, WipePattern};
use rndr_core::motion::{self, Curve, Easing, FlipAxis, Hinge, MotionSettings, Prop, Transition};
use rndr_core::*;

fn sim() -> (Sim, Entity) {
    let mut sim = Sim::new();
    sim.world().insert_resource(Viewport::new(400.0, 300.0));
    let root = sim.world().spawn((Layout {
        width: Size::Fill,
        height: Size::Fill,
        padding: 20.0,
        ..Layout::column()
    },));
    (sim, root)
}

/// A 120 by 80 control at (20, 20).
fn button(sim: &mut Sim, parent: Entity) -> Entity {
    let e = sim.world().spawn((Layout {
        width: Size::Px(120.0),
        height: Size::Px(80.0),
        ..Layout::column()
    },));
    set_parent(sim.world(), e, parent);
    e
}

/// A 40 by 40 child at its parent's top-left corner.
fn child(sim: &mut Sim, parent: Entity) -> Entity {
    let e = sim.world().spawn((Layout {
        width: Size::Px(40.0),
        height: Size::Px(40.0),
        ..Layout::column()
    },));
    set_parent(sim.world(), e, parent);
    e
}

fn step(sim: &mut Sim, ms: u64) {
    sim.advance(Duration::from_millis(ms));
    sim.update();
}

fn linear(seconds: f32) -> motion::Anim {
    Curve::tween(seconds, Easing::Linear).into()
}

fn rect(sim: &mut Sim, e: Entity) -> Rect {
    *sim.world().get::<Rect>(e).unwrap()
}

fn drawn(h: [f32; 9], p: [f32; 2]) -> [f32; 2] {
    homography::project(h, p).unwrap()
}

/// Just inside and just outside the drawn edge through layout point `p`,
/// moving along the line from the drawn center `c`.
fn across(h: [f32; 9], c: [f32; 2], p: [f32; 2]) -> ([f32; 2], [f32; 2]) {
    let c = drawn(h, c);
    let e = drawn(h, p);
    let d = [e[0] - c[0], e[1] - c[1]];
    let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
    let u = [d[0] / len, d[1] / len];
    (
        [e[0] - u[0] * 1.5, e[1] - u[1] * 1.5],
        [e[0] + u[0] * 1.5, e[1] + u[1] * 1.5],
    )
}

#[test]
fn a_turned_control_is_hit_where_it_is_drawn_at_its_near_and_far_edges() {
    let (mut s, root) = sim();
    let b = button(&mut s, root);
    let turn = Perspective::rotate_y(0.6).with_distance(120.0);
    s.world().insert(b, turn);
    s.update();
    let r = rect(&mut s, b);
    assert_eq!((r.x, r.y, r.w, r.h), (20.0, 20.0, 120.0, 80.0));
    let h = turn.homography(r);
    let center = [80.0, 60.0];
    // The near (left) edge grows past the layout rect, the far (right)
    // edge shrinks inside it.
    let near = drawn(h, [20.0, 60.0]);
    let far = drawn(h, [140.0, 60.0]);
    assert!(near[0] < 15.0 && far[0] < 125.0, "{near:?} {far:?}");
    assert_eq!(hit_test(s.world(), 14.0, 60.0), Some(b), "near edge");
    assert_ne!(hit_test(s.world(), 130.0, 60.0), Some(b), "far edge");
    for edge in [
        [20.0, 60.0],
        [140.0, 60.0],
        [80.0, 20.0],
        [80.0, 100.0],
        [20.0, 22.0],
        [138.0, 98.0],
    ] {
        let (inside, outside) = across(h, center, edge);
        assert_eq!(
            hit_test(s.world(), inside[0], inside[1]),
            Some(b),
            "inside {edge:?}"
        );
        assert_ne!(
            hit_test(s.world(), outside[0], outside[1]),
            Some(b),
            "outside {edge:?}"
        );
    }
}

#[test]
fn children_of_a_turned_control_are_hit_where_they_are_drawn() {
    let (mut s, root) = sim();
    let b = button(&mut s, root);
    let c = child(&mut s, b);
    let turn = Perspective::rotate_x(0.7)
        .with_distance(150.0)
        .with_origin(0.5, 0.0);
    s.world().insert(b, turn);
    s.update();
    let r = rect(&mut s, b);
    let cr = rect(&mut s, c);
    assert_eq!((cr.x, cr.y), (20.0, 20.0));
    let h = turn.homography(r);
    let at = drawn(h, [40.0, 40.0]);
    assert_eq!(hit_test(s.world(), at[0], at[1]), Some(c));
    // The bottom edge of the child's layout rect comes toward the viewer
    // and is drawn lower: its layout spot is now the parent's top part.
    let (inside, outside) = across(h, [40.0, 40.0], [40.0, 60.0]);
    assert_eq!(hit_test(s.world(), inside[0], inside[1]), Some(c));
    assert_eq!(hit_test(s.world(), outside[0], outside[1]), Some(b));
    // A grandchild's own Transform composes under the parent's turn.
    s.world().insert(c, Transform::translate(30.0, 0.0));
    s.update();
    let at = drawn(h, [80.0, 40.0]);
    assert_eq!(hit_test(s.world(), at[0], at[1]), Some(c));
}

#[test]
fn a_hidden_backface_facing_away_is_not_hit_nor_anything_inside_it() {
    let (mut s, root) = sim();
    let b = button(&mut s, root);
    let c = child(&mut s, b);
    s.world().insert(
        b,
        Perspective::rotate_y(PI * 0.75).with_backface(Backface::Hidden),
    );
    s.update();
    assert_eq!(hit_test(s.world(), 80.0, 60.0), Some(root));
    assert_eq!(hit_test(s.world(), 100.0, 40.0), Some(root));
    // The same turn with a visible backface is hit, mirrored: the child at
    // the layout left is drawn on the right.
    s.world().insert(b, Perspective::rotate_y(PI * 0.75));
    s.update();
    let h = Perspective::rotate_y(PI * 0.75).homography(rect(&mut s, b));
    let at = drawn(h, [40.0, 40.0]);
    assert!(at[0] > 80.0, "mirrored: {at:?}");
    assert_eq!(hit_test(s.world(), at[0], at[1]), Some(c));
    assert_eq!(hit_test(s.world(), 80.0, 60.0), Some(b));
}

#[test]
fn an_edge_on_sheet_is_not_hit() {
    let (mut s, root) = sim();
    let b = button(&mut s, root);
    child(&mut s, b);
    for turn in [
        Perspective::rotate_y(FRAC_PI_2),
        Perspective::rotate_x(-FRAC_PI_2),
        Perspective::rotate_y(FRAC_PI_2).with_distance(0.0),
    ] {
        s.world().insert(b, turn);
        s.update();
        for x in [79.0, 80.0, 81.0] {
            assert_eq!(hit_test(s.world(), x, 60.0), Some(root), "{turn:?}");
        }
        // Not even exactly on the line the sheet collapses to.
        let h = turn.homography(rect(&mut s, b));
        for p in [[30.0, 30.0], [50.0, 60.0], [130.0, 90.0]] {
            if let Some(at) = homography::project(h, p) {
                assert_eq!(
                    hit_test(s.world(), at[0], at[1]),
                    Some(root),
                    "{turn:?} {p:?}"
                );
            }
        }
    }
}

#[test]
fn the_turn_applies_first_and_the_transform_to_the_result() {
    let (mut s, root) = sim();
    let b = button(&mut s, root);
    let turn = Perspective::rotate_y(0.8).with_distance(140.0);
    let transform = Transform {
        translate: [90.0, 30.0],
        scale: [1.5, 0.75],
        ..Transform::IDENTITY
    };
    s.world().insert(b, turn);
    s.world().insert(b, transform);
    s.update();
    let r = rect(&mut s, b);
    let [a, bb, c, d, tx, ty] = transform.matrix(r);
    let affine = [a, c, tx, bb, d, ty, 0.0, 0.0, 1.0];
    let h = homography::mul(affine, turn.homography(r));
    let center = [80.0, 60.0];
    for edge in [[20.0, 60.0], [140.0, 60.0], [80.0, 20.0], [80.0, 100.0]] {
        let (inside, outside) = across(h, center, edge);
        assert_eq!(
            hit_test(s.world(), inside[0], inside[1]),
            Some(b),
            "inside {edge:?}"
        );
        assert_ne!(
            hit_test(s.world(), outside[0], outside[1]),
            Some(b),
            "outside {edge:?}"
        );
    }
}

#[test]
fn a_turned_group_misses_outside_its_parents_clip() {
    let (mut s, root) = sim();
    let frame = s.world().spawn((Layout {
        width: Size::Px(100.0),
        height: Size::Px(80.0),
        ..Layout::column()
    },));
    set_parent(s.world(), frame, root);
    let b = button(&mut s, frame);
    s.world()
        .insert(b, Perspective::rotate_y(0.6).with_distance(120.0));
    s.update();
    // Drawn past the frame's left edge, but the frame clips it.
    assert_eq!(hit_test(s.world(), 18.0, 60.0), Some(root));
    assert_eq!(hit_test(s.world(), 30.0, 60.0), Some(b));
}

#[test]
fn presets_hide_at_their_documented_values() {
    let t = Transition::flip_x(1.0);
    assert_eq!(
        (t.rotate, t.opacity, t.pivot, t.wipe),
        ([1.0, 0.0], 1.0, None, None)
    );
    let t = Transition::flip_y(-2.0);
    assert_eq!((t.rotate, t.opacity), ([0.0, -2.0], 1.0));
    for (hinge, rotate, pivot) in [
        (Hinge::Top, [-1.0, 0.0], [0.5, 0.0]),
        (Hinge::Bottom, [1.0, 0.0], [0.5, 1.0]),
        (Hinge::Left, [0.0, 1.0], [0.0, 0.5]),
        (Hinge::Right, [0.0, -1.0], [1.0, 0.5]),
    ] {
        let t = Transition::fold(hinge, 1.0);
        assert_eq!(
            (t.rotate, t.pivot, t.opacity),
            (rotate, Some(pivot), 1.0),
            "{hinge:?}"
        );
    }
    let patterns = [
        (
            Transition::wipe(WipePattern::Linear { angle: 0.3 }),
            WipePattern::Linear { angle: 0.3 },
        ),
        (
            Transition::blinds(6),
            WipePattern::Blinds {
                count: 6,
                angle: FRAC_PI_2,
            },
        ),
        (Transition::iris(), WipePattern::Iris),
        (Transition::clock(), WipePattern::Clock),
        (Transition::barn(true), WipePattern::Barn { vertical: true }),
        (Transition::checker(5), WipePattern::Checker { cells: 5 }),
    ];
    for (t, pattern) in patterns {
        assert_eq!(
            (t.wipe, t.opacity, t.rotate),
            (Some(pattern), 1.0, [0.0, 0.0])
        );
    }
    let t = Transition::flip_y(PI)
        .faded()
        .with_pivot(0.0, 1.0)
        .with_backface(Backface::Hidden)
        .mirrored();
    assert_eq!(
        (t.rotate, t.opacity, t.pivot, t.backface),
        ([0.0, -PI], 0.0, Some([0.0, 1.0]), Some(Backface::Hidden))
    );
    // Existing presets gain nothing.
    for t in [
        Transition::fade(),
        Transition::blur(3.0),
        Transition::dissolve(),
        Transition::scale(0.9),
        Transition::slide(4.0, 0.0),
    ] {
        assert_eq!(
            (t.rotate, t.pivot, t.backface, t.wipe),
            ([0.0, 0.0], None, None, None)
        );
    }
}

#[test]
fn entering_starts_at_each_presets_hidden_values_and_comes_to_rest() {
    let cases = [
        (Transition::flip_x(1.2), Some((1.2, 0.0)), None, [0.5, 0.5]),
        (
            Transition::flip_y(-0.9),
            Some((0.0, -0.9)),
            None,
            [0.5, 0.5],
        ),
        (
            Transition::fold(Hinge::Top, FRAC_PI_2),
            Some((-FRAC_PI_2, 0.0)),
            None,
            [0.5, 0.0],
        ),
        (
            Transition::iris(),
            None,
            Some(WipePattern::Iris),
            [0.5, 0.5],
        ),
        (
            Transition::blinds(4),
            None,
            Some(WipePattern::Blinds {
                count: 4,
                angle: FRAC_PI_2,
            }),
            [0.5, 0.5],
        ),
        (
            Transition::clock(),
            None,
            Some(WipePattern::Clock),
            [0.5, 0.5],
        ),
        (
            Transition::barn(false),
            None,
            Some(WipePattern::Barn { vertical: false }),
            [0.5, 0.5],
        ),
        (
            Transition::checker(3),
            None,
            Some(WipePattern::Checker { cells: 3 }),
            [0.5, 0.5],
        ),
    ];
    for (transition, turn, pattern, origin) in cases {
        let (mut s, root) = sim();
        let c = button(&mut s, root);
        s.update();
        motion::enter(s.world(), c, transition.with_anim(linear(0.4)));
        s.update();
        let w = s.world();
        assert_eq!(w.get::<Opacity>(c).unwrap().0, 1.0, "{transition:?}");
        match turn {
            Some((x, y)) => {
                let p = *w.get::<Perspective>(c).unwrap();
                assert_eq!((p.rotate_x, p.rotate_y, p.origin), (x, y, origin));
            }
            None => assert!(w.get::<Perspective>(c).is_none(), "{transition:?}"),
        }
        match pattern {
            Some(pattern) => {
                let wipe = *w.get::<Wipe>(c).unwrap();
                assert_eq!((wipe.pattern, wipe.amount), (pattern, 1.0));
            }
            None => assert!(w.get::<Wipe>(c).is_none(), "{transition:?}"),
        }
        step(&mut s, 200);
        if let Some(p) = s.world().get::<Perspective>(c).copied() {
            let t = turn.unwrap();
            assert!((p.rotate_x - t.0 / 2.0).abs() < 0.02, "half way {p:?}");
            assert!((p.rotate_y - t.1 / 2.0).abs() < 0.02, "half way {p:?}");
        }
        if let Some(wipe) = s.world().get::<Wipe>(c).copied() {
            assert!((wipe.amount - 0.5).abs() < 0.02, "half way {wipe:?}");
        }
        step(&mut s, 300);
        let w = s.world();
        if let Some(p) = w.get::<Perspective>(c) {
            assert_eq!((p.rotate_x, p.rotate_y), (0.0, 0.0));
        }
        if let Some(wipe) = w.get::<Wipe>(c) {
            assert_eq!(wipe.amount, 0.0);
        }
    }
}

#[test]
fn a_plain_fade_leaves_the_entitys_own_turn_and_wipe_alone() {
    let (mut s, root) = sim();
    let c = button(&mut s, root);
    let turn = Perspective::rotate_y(0.3).with_backface(Backface::Hidden);
    let wipe = Wipe::new(WipePattern::Iris, 0.25);
    s.world().insert(c, turn);
    s.world().insert(c, wipe);
    s.update();
    motion::enter(s.world(), c, Transition::fade().with_anim(linear(0.2)));
    s.update();
    step(&mut s, 300);
    assert_eq!(*s.world().get::<Perspective>(c).unwrap(), turn);
    assert_eq!(*s.world().get::<Wipe>(c).unwrap(), wipe);
}

#[test]
fn a_wipe_exit_keeps_the_entitys_softness_and_despawns() {
    let (mut s, root) = sim();
    let c = button(&mut s, root);
    s.world().insert(
        c,
        Wipe {
            softness: 6.0,
            ..Wipe::new(WipePattern::Clock, 0.0)
        },
    );
    s.update();
    motion::exit(s.world(), c, Transition::barn(true).with_anim(linear(0.4)));
    s.update();
    step(&mut s, 200);
    let wipe = *s.world().get::<Wipe>(c).unwrap();
    assert_eq!(wipe.pattern, WipePattern::Barn { vertical: true });
    assert_eq!(wipe.softness, 6.0);
    assert!((wipe.amount - 0.5).abs() < 0.02, "{wipe:?}");
    step(&mut s, 300);
    step(&mut s, 16);
    assert!(!s.world().is_alive(c));
}

/// Two 120 by 80 faces stacked at (20, 20); the back starts turned away.
fn card(sim: &mut Sim, root: Entity) -> (Entity, Entity) {
    let holder = button(sim, root);
    let face = |sim: &mut Sim| {
        let e = sim.world().spawn((
            Layout {
                width: Size::Px(120.0),
                height: Size::Px(80.0),
                ..Layout::column()
            },
            Absolute {
                left: Some(0.0),
                top: Some(0.0),
                ..Absolute::default()
            },
        ));
        set_parent(sim.world(), e, holder);
        e
    };
    let front = face(sim);
    let back = face(sim);
    sim.world().insert(
        back,
        Perspective::rotate_y(PI).with_backface(Backface::Hidden),
    );
    (front, back)
}

fn turn_y(s: &mut Sim, e: Entity) -> f32 {
    s.world().get::<Perspective>(e).unwrap().rotate_y
}

#[test]
fn a_flip_turns_the_two_faces_a_half_turn_apart_and_swaps_at_the_quarter() {
    let (mut s, root) = sim();
    let (front, back) = card(&mut s, root);
    s.update();
    assert_eq!(hit_test(s.world(), 80.0, 60.0), Some(front), "back hidden");
    motion::flip(s.world(), front, back, FlipAxis::Y, true, linear(1.0));
    s.update();
    for (ms, front_turn) in [
        (250, PI / 4.0),
        (230, 0.48 * PI),
        (40, 0.52 * PI),
        (230, 0.75 * PI),
    ] {
        step(&mut s, ms);
        let (f, b) = (turn_y(&mut s, front), turn_y(&mut s, back));
        assert!((f - front_turn).abs() < 0.02, "front {f} at {front_turn}");
        assert!((f - b - PI).abs() < 1.0e-4, "half a turn apart: {f} {b}");
        let shown = if front_turn < FRAC_PI_2 { front } else { back };
        assert_eq!(hit_test(s.world(), 80.0, 60.0), Some(shown), "{front_turn}");
        let fp = *s.world().get::<Perspective>(front).unwrap();
        let bp = *s.world().get::<Perspective>(back).unwrap();
        assert_eq!(fp.shows(), front_turn < FRAC_PI_2);
        assert_eq!(bp.shows(), front_turn > FRAC_PI_2);
        assert_eq!(
            (fp.backface, bp.backface),
            (Backface::Hidden, Backface::Hidden)
        );
    }
    step(&mut s, 400);
    assert_eq!((turn_y(&mut s, front), turn_y(&mut s, back)), (PI, 0.0));
    assert!(
        s.world().is_alive(front) && s.world().is_alive(back),
        "both stay"
    );
    // Flipping back turns the same way round: the front comes in from -PI.
    motion::flip(s.world(), back, front, FlipAxis::Y, true, linear(1.0));
    s.update();
    step(&mut s, 250);
    let (f, b) = (turn_y(&mut s, front), turn_y(&mut s, back));
    assert!(
        (b - PI / 4.0).abs() < 0.02 && (f + 0.75 * PI).abs() < 0.02,
        "{b} {f}"
    );
    // Reversing mid-flip turns both back from where they are.
    motion::flip(s.world(), front, back, FlipAxis::Y, true, linear(1.0));
    s.update();
    let (f2, b2) = (turn_y(&mut s, front), turn_y(&mut s, back));
    assert!((f2 - f).abs() < 0.02 && (b2 - b).abs() < 0.02, "no jump");
    step(&mut s, 1100);
    assert_eq!(hit_test(s.world(), 80.0, 60.0), Some(back));
    let (f, b) = (turn_y(&mut s, front), turn_y(&mut s, back));
    assert!(
        (b - 0.0).abs() < 1.0e-4 && (f + PI).abs() < 1.0e-4,
        "{b} {f}"
    );
}

#[test]
fn a_flip_about_x_uses_rotate_x() {
    let (mut s, root) = sim();
    let (front, back) = card(&mut s, root);
    s.world().insert(
        back,
        Perspective::rotate_x(PI).with_backface(Backface::Hidden),
    );
    s.update();
    motion::flip(s.world(), front, back, FlipAxis::X, false, linear(1.0));
    s.update();
    step(&mut s, 250);
    let f = *s.world().get::<Perspective>(front).unwrap();
    let b = *s.world().get::<Perspective>(back).unwrap();
    assert!((f.rotate_x + PI / 4.0).abs() < 0.02, "{f:?}");
    assert!((b.rotate_x - 0.75 * PI).abs() < 0.02, "{b:?}");
    assert_eq!((f.rotate_y, b.rotate_y), (0.0, 0.0));
}

#[test]
fn a_flip_replace_turns_the_new_in_from_the_other_side() {
    let (mut s, root) = sim();
    let old = button(&mut s, root);
    s.update();
    let new = button(&mut s, root);
    s.update();
    let flip = Transition::flip_y(PI).with_backface(Backface::Hidden);
    motion::replace(s.world(), old, new, flip.with_anim(linear(1.0)));
    s.update();
    assert_eq!(turn_y(&mut s, new), -PI);
    assert_eq!(hit_test(s.world(), 80.0, 60.0), Some(old));
    step(&mut s, 300);
    let (o, n) = (turn_y(&mut s, old), turn_y(&mut s, new));
    assert!(
        (o - 0.3 * PI).abs() < 0.02 && (o - n - PI).abs() < 1.0e-4,
        "{o} {n}"
    );
    assert_eq!(hit_test(s.world(), 80.0, 60.0), Some(old));
    step(&mut s, 400);
    assert_eq!(hit_test(s.world(), 80.0, 60.0), Some(new), "back shows");
    step(&mut s, 400);
    step(&mut s, 16);
    assert!(!s.world().is_alive(old));
    assert_eq!(turn_y(&mut s, new), 0.0);
}

#[test]
fn under_reduced_motion_turns_jump_and_wipes_fade() {
    let (mut s, root) = sim();
    s.world().insert_resource(MotionSettings {
        reduced_motion: true,
        ..Default::default()
    });
    let a = button(&mut s, root);
    s.update();
    motion::enter(s.world(), a, Transition::flip_y(1.0).with_anim(linear(1.0)));
    s.update();
    assert_eq!(turn_y(&mut s, a), 0.0, "jumps to rest");
    let b = button(&mut s, root);
    s.update();
    motion::enter(s.world(), b, Transition::iris().with_anim(linear(1.0)));
    s.update();
    assert!(s.world().get::<Wipe>(b).is_none(), "no wipe");
    assert!(s.world().get::<Opacity>(b).unwrap().0 < 0.2, "fades in");
    step(&mut s, 100);
    let mid = s.world().get::<Opacity>(b).unwrap().0;
    assert!(mid > 0.2 && mid < 0.9, "{mid}");
    step(&mut s, 100);
    assert_eq!(s.world().get::<Opacity>(b).unwrap().0, 1.0, "short fade");
    // A flip swaps the faces at once.
    let (front, back) = card(&mut s, root);
    s.update();
    motion::flip(s.world(), front, back, FlipAxis::Y, true, linear(1.0));
    s.update();
    assert_eq!((turn_y(&mut s, front), turn_y(&mut s, back)), (PI, 0.0));
    // Animating the wipe amount directly is a short fade too.
    motion::animate(s.world(), a, Prop::Wipe, 1.0, linear(1.0));
    s.update();
    step(&mut s, 90);
    let w = s.world().get::<Wipe>(a).unwrap().amount;
    assert!(w > 0.1 && w < 0.9, "{w}");
    step(&mut s, 120);
    assert_eq!(s.world().get::<Wipe>(a).unwrap().amount, 1.0);
}

#[test]
fn the_part_of_a_sheet_behind_the_viewer_is_not_hit() {
    let (mut s, root) = sim();
    let b = button(&mut s, root);
    // At 40 points the left edge swings past the viewer.
    let turn = Perspective::rotate_y(1.3).with_distance(40.0);
    s.world().insert(b, turn);
    s.update();
    let h = turn.homography(rect(&mut s, b));
    let behind = [25.0, 60.0];
    assert!(homography::project(h, behind).is_none());
    // Dividing by the negative w anyway lands to the right, where nothing
    // in front of the viewer is drawn.
    let w = h[6] * behind[0] + h[7] * behind[1] + h[8];
    let ghost = [
        (h[0] * behind[0] + h[1] * behind[1] + h[2]) / w,
        (h[3] * behind[0] + h[4] * behind[1] + h[5]) / w,
    ];
    assert!(ghost[0] > 100.0, "{ghost:?}");
    assert_eq!(hit_test(s.world(), ghost[0], ghost[1]), Some(root));
    // The far part is in front and hit.
    let far = homography::project(h, [130.0, 60.0]).unwrap();
    assert_eq!(hit_test(s.world(), far[0], far[1]), Some(b));
}
