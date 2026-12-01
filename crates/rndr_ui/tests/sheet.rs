//! Sheets and drawers: detents, opening from code and the keyboard, drags
//! on the grabber and the content, drawers, and remount.
use std::time::Duration;

use rndr_core::motion::{self, Prop};
use rndr_core::*;
use rndr_ui::sheet::*;
use rndr_ui::{UiError, UiId, UiPlugin};

fn sim() -> (Sim, Entity) {
    let mut sim = Sim::new();
    sim.app.add_plugin(UiPlugin);
    sim.app.add_system(Schedule::Update, apply_scroll);
    sim.world().insert_resource(Viewport::new(600.0, 800.0));
    let root = sim.world().spawn((Layout {
        width: Size::Fill,
        height: Size::Fill,
        ..Layout::column()
    },));
    sim.update();
    (sim, root)
}

fn run(sim: &mut Sim, ms: u64) {
    for _ in 0..ms / 16 {
        sim.advance(Duration::from_millis(16));
        sim.update();
    }
}

fn frame(sim: &mut Sim, at: [f32; 2], pressed: bool, down: bool) {
    let input = sim.world().resource_mut::<Input>().unwrap();
    input.pointer.position = at;
    input.pointer.press_at = pressed.then_some(at);
    input.pointer.pressed = pressed;
    input.pointer.down = down;
    input.pointer.released = !down && !pressed;
    input.pointer.button = PointerButton::Left;
    sim.advance(Duration::from_millis(16));
    sim.update();
}

fn offset(sim: &mut Sim, e: Entity) -> [f32; 2] {
    [Prop::X, Prop::Y].map(|p| motion::value(sim.world(), e, p).unwrap_or(0.0))
}

fn bottom(sim: &mut Sim, root: Entity) -> SheetHandle {
    let h = Sheet::mount(
        sim.world(),
        root,
        UiId(7),
        SheetProps::new("Details", 600.0).detents([72.0, 300.0, 600.0]),
    )
    .unwrap();
    sim.update();
    sim.update();
    h
}

#[test]
fn a_bottom_sheet_peeks_and_opens_to_each_detent() {
    let (mut s, root) = sim();
    let h = bottom(&mut s, root);
    let r = *s.world().get::<Rect>(h.root).unwrap();
    assert_eq!(r.h, 600.0);
    assert!((r.y - (800.0 - 72.0)).abs() < 0.5, "a 72-point peek: {r:?}");
    assert_eq!(h.detent(s.world()), Some(0));
    assert!(h.open_to(s.world(), 2));
    assert!(!h.open_to(s.world(), 3));
    run(&mut s, 1200);
    assert!((offset(&mut s, h.root)[1] + 528.0).abs() < 0.5);
    assert_eq!(h.detent(s.world()), Some(2));
}

#[test]
fn arrow_keys_step_a_bottom_sheet_open_and_shut() {
    let (mut s, root) = sim();
    let h = bottom(&mut s, root);
    let nav = s.world().get::<KeyNavigation>(h.root).expect("keyboard").0;
    let up = KeyEvent::named(NamedKey::ArrowUp, Modifiers::default());
    let down = KeyEvent::named(NamedKey::ArrowDown, Modifiers::default());
    assert!(nav(s.world(), h.root, &up));
    assert_eq!(h.detent(s.world()), Some(1), "up opens");
    assert!(nav(s.world(), h.root, &up));
    assert_eq!(h.detent(s.world()), Some(2));
    assert!(nav(s.world(), h.root, &down));
    assert_eq!(h.detent(s.world()), Some(1), "down closes");
}

#[test]
fn a_flick_on_the_grabber_opens_the_sheet() {
    let (mut s, root) = sim();
    let h = bottom(&mut s, root);
    let g = *s.world().get::<Rect>(h.grabber).unwrap();
    let mut at = [g.x + g.w * 0.5, g.y + g.h * 0.5];
    frame(&mut s, at, true, true);
    for _ in 0..5 {
        at[1] -= 30.0;
        frame(&mut s, at, false, true);
    }
    frame(&mut s, at, false, false);
    run(&mut s, 1200);
    assert_eq!(h.detent(s.world()), Some(2), "skipped past half");
}

#[test]
fn dragging_content_moves_a_part_open_sheet_and_scrolls_an_open_one() {
    let (mut s, root) = sim();
    let h = bottom(&mut s, root);
    let tall = s.world().spawn((Layout {
        width: Size::Fill,
        height: Size::Px(3000.0),
        ..Layout::column()
    },));
    set_parent(s.world(), tall, h.content);
    h.open_to(s.world(), 1);
    run(&mut s, 1200);
    // Part open: pushing up on the content raises the sheet.
    let y0 = offset(&mut s, h.root)[1];
    let mut at = [300.0, 650.0];
    frame(&mut s, at, true, true);
    for _ in 0..5 {
        at[1] -= 20.0;
        frame(&mut s, at, false, true);
    }
    assert!(offset(&mut s, h.root)[1] < y0 - 60.0);
    assert_eq!(s.world().get::<Scroll>(h.content).unwrap().offset[1], 0.0);
    frame(&mut s, at, false, false);
    h.open_to(s.world(), 2);
    run(&mut s, 1200);
    // Fully open: pushing up scrolls the content instead.
    let mut at = [300.0, 500.0];
    frame(&mut s, at, true, true);
    for _ in 0..5 {
        at[1] -= 20.0;
        frame(&mut s, at, false, true);
    }
    assert!(s.world().get::<Scroll>(h.content).unwrap().offset[1] < -40.0);
    assert!((offset(&mut s, h.root)[1] + 528.0).abs() < 0.5);
}

#[test]
fn a_left_drawer_slides_in_and_a_right_one_steps_with_left_arrow() {
    let (mut s, root) = sim();
    let left = Sheet::mount(
        s.world(),
        root,
        UiId(1),
        SheetProps::new("Navigation", 280.0)
            .edge(SheetEdge::Left)
            .detents([0.0, 280.0]),
    )
    .unwrap();
    s.update();
    let r = *s.world().get::<Rect>(left.root).unwrap();
    assert!((r.x + 280.0).abs() < 0.5, "hidden off the left edge: {r:?}");
    assert_eq!(left.grabber, left.root, "a drawer drags from anywhere");
    left.open_to(s.world(), 1);
    run(&mut s, 1200);
    assert!((offset(&mut s, left.root)[0] - 280.0).abs() < 0.5);

    let right = Sheet::mount(
        s.world(),
        root,
        UiId(2),
        SheetProps::new("Inspector", 300.0)
            .edge(SheetEdge::Right)
            .detents([0.0, 300.0]),
    )
    .unwrap();
    s.update();
    let nav = s.world().get::<KeyNavigation>(right.root).unwrap().0;
    let l = KeyEvent::named(NamedKey::ArrowLeft, Modifiers::default());
    assert!(nav(s.world(), right.root, &l));
    assert_eq!(
        right.detent(s.world()),
        Some(1),
        "left arrow opens a right drawer"
    );
}

#[test]
fn a_remount_keeps_the_detent_and_bad_props_are_refused() {
    let (mut s, root) = sim();
    let h = bottom(&mut s, root);
    h.open_to(s.world(), 1);
    run(&mut s, 1200);
    let again = bottom(&mut s, root);
    assert_eq!(again, h);
    run(&mut s, 600);
    assert_eq!(h.detent(s.world()), Some(1));
    assert_eq!(
        Sheet::mount(s.world(), root, UiId(8), SheetProps::new(" ", 300.0)),
        Err(UiError::InvalidProps)
    );
    assert_eq!(
        Sheet::mount(
            s.world(),
            root,
            UiId(7),
            SheetProps::new("Details", 600.0).edge(SheetEdge::Left)
        ),
        Err(UiError::InvalidProps),
        "the edge is fixed for an id"
    );
}
