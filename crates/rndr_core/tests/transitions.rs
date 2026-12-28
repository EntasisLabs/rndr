//! Corner morphs, blur and dissolve transitions, and in-place replace.
use std::time::Duration;

use rndr_core::filter::Dissolve;
use rndr_core::motion::{self, Curve, Easing, MotionSettings, Prop, Transition};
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

fn card(sim: &mut Sim, parent: Entity) -> Entity {
    let e = sim.world().spawn((
        Layout {
            width: Size::Px(120.0),
            height: Size::Px(80.0),
            ..Layout::column()
        },
        Radius(4.0),
    ));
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

#[test]
fn radius_morphs_and_jumps_under_reduced_motion() {
    let (mut s, root) = sim();
    let c = card(&mut s, root);
    s.update();
    motion::animate(s.world(), c, Prop::Radius, 40.0, linear(0.4));
    s.update();
    step(&mut s, 200);
    let mid = s.world().get::<Radius>(c).unwrap().0;
    assert!(mid > 10.0 && mid < 34.0, "half way: {mid}");
    step(&mut s, 400);
    assert_eq!(s.world().get::<Radius>(c).unwrap().0, 40.0);
    s.world().insert_resource(MotionSettings {
        reduced_motion: true,
        ..Default::default()
    });
    motion::animate(s.world(), c, Prop::Radius, 0.0, linear(0.4));
    s.update();
    assert_eq!(s.world().get::<Radius>(c).unwrap().0, 0.0, "jumps");
}

#[test]
fn a_blur_entrance_clears_and_a_plain_fade_leaves_app_blur_alone() {
    let (mut s, root) = sim();
    let a = card(&mut s, root);
    s.update();
    motion::enter(s.world(), a, Transition::blur(12.0).with_anim(linear(0.3)));
    s.update();
    assert!(s.world().get::<Blur>(a).unwrap().0 > 11.0, "starts blurred");
    step(&mut s, 150);
    let mid = s.world().get::<Blur>(a).unwrap().0;
    assert!(mid > 1.0 && mid < 11.0, "{mid}");
    step(&mut s, 400);
    assert_eq!(s.world().get::<Blur>(a).unwrap().0, 0.0);
    // A fade without blur never touches an app's own Blur.
    let b = card(&mut s, root);
    s.world().insert(b, Blur(3.0));
    s.update();
    motion::enter(s.world(), b, Transition::fade().with_anim(linear(0.2)));
    step(&mut s, 300);
    assert_eq!(s.world().get::<Blur>(b).unwrap().0, 3.0);
}

#[test]
fn a_dissolve_exit_breaks_up_then_despawns() {
    let (mut s, root) = sim();
    let c = card(&mut s, root);
    s.update();
    motion::exit(s.world(), c, Transition::dissolve().with_anim(linear(0.4)));
    s.update();
    step(&mut s, 200);
    let amount = s.world().get::<Dissolve>(c).unwrap().0;
    assert!(amount > 0.2 && amount < 0.8, "{amount}");
    assert_eq!(s.world().get::<Opacity>(c).unwrap().0, 1.0, "no fade");
    step(&mut s, 400);
    step(&mut s, 16);
    assert!(!s.world().is_alive(c));
    // Entering by dissolve ends whole, with no Dissolve left behind.
    let d = card(&mut s, root);
    s.update();
    motion::enter(s.world(), d, Transition::dissolve().with_anim(linear(0.2)));
    s.update();
    assert!(s.world().get::<Dissolve>(d).is_some_and(|x| x.0 > 0.9));
    step(&mut s, 300);
    assert!(s.world().get::<Dissolve>(d).is_none());
}

#[test]
fn replace_overlays_the_old_where_it_was_and_the_new_takes_the_slot() {
    let (mut s, root) = sim();
    let old = card(&mut s, root);
    s.update();
    let was = *s.world().get::<Rect>(old).unwrap();
    let new = card(&mut s, root);
    // The new card sits after the old in flow until the old lifts out.
    s.update();
    motion::replace(
        s.world(),
        old,
        new,
        Transition::blur(8.0).with_anim(linear(0.3)),
    );
    s.update();
    let r = *s.world().get::<Rect>(old).unwrap();
    assert_eq!(
        (r.x, r.y, r.w, r.h),
        (was.x, was.y, was.w, was.h),
        "stays put"
    );
    let n = *s.world().get::<Rect>(new).unwrap();
    assert_eq!((n.x, n.y), (was.x, was.y), "new takes the slot");
    assert!(
        s.world().get::<Blur>(new).unwrap().0 > 7.0,
        "new starts blurred"
    );
    step(&mut s, 200);
    assert!(s.world().get::<Opacity>(old).unwrap().0 < 0.8, "old fading");
    step(&mut s, 400);
    step(&mut s, 16);
    assert!(!s.world().is_alive(old));
    assert_eq!(s.world().get::<Blur>(new).unwrap().0, 0.0);
}

#[test]
fn elevation_animates_the_scene_height() {
    let (mut s, root) = sim();
    let c = card(&mut s, root);
    s.world().insert(c, rndr_core::light::Elevation(2.0));
    s.update();
    motion::animate(s.world(), c, Prop::Elevation, 24.0, linear(0.4));
    s.update();
    step(&mut s, 200);
    let mid = s.world().get::<rndr_core::light::Elevation>(c).unwrap().0;
    assert!(mid > 6.0 && mid < 20.0, "rising: {mid}");
    step(&mut s, 400);
    assert_eq!(
        s.world().get::<rndr_core::light::Elevation>(c).unwrap().0,
        24.0
    );
}

#[test]
fn turns_and_wipes_animate_from_where_they_are_and_keep_their_settings() {
    use rndr_core::filter::{Wipe, WipePattern};
    let (mut s, root) = sim();
    let c = card(&mut s, root);
    let turn = Perspective::rotate_y(0.5)
        .with_origin(0.0, 0.5)
        .with_backface(Backface::Hidden);
    let blinds = WipePattern::Blinds {
        count: 6,
        angle: 0.0,
    };
    s.world().insert(c, turn);
    s.world().insert(c, Wipe::new(blinds, 0.25));
    s.update();
    motion::animate(s.world(), c, Prop::RotateY, 1.5, linear(0.4));
    motion::animate(s.world(), c, Prop::Wipe, 0.75, linear(0.4));
    s.update();
    step(&mut s, 200);
    let mid = *s.world().get::<Perspective>(c).unwrap();
    assert!((mid.rotate_y - 1.0).abs() < 0.05, "{mid:?}");
    assert_eq!((mid.origin, mid.backface), (turn.origin, turn.backface));
    let wipe = *s.world().get::<Wipe>(c).unwrap();
    assert!((wipe.amount - 0.5).abs() < 0.05, "{wipe:?}");
    assert_eq!(wipe.pattern, blinds);
    step(&mut s, 400);
    let end = s.world().get::<Perspective>(c).unwrap().rotate_y;
    assert!((end - 1.5).abs() < 1.0e-3, "{end}");
}
