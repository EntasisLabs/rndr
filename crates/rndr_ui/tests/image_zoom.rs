//! `ImageZoom` and the `ZoomPan` math.
use rndr_core::*;
use rndr_ui::*;

const VIEW: [f32; 2] = [400., 200.];
const IMAGE: [f32; 2] = [800., 800.];

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

/// A 400×200 viewer at (20, 20) over an 800×800 image.
fn setup(value: ZoomPan) -> (App, Entity, ImageZoomHandle) {
    let mut app = App::new();
    app.add_plugin(UiPlugin);
    app.world_mut().insert_resource(InteractionMotion::snap());
    app.world_mut().insert_resource(Viewport::new(600., 600.));
    let host = app.world_mut().spawn((Layout {
        width: Size::Fill,
        height: Size::Fill,
        padding: 20.,
        ..Layout::column()
    },));
    let frame = app.world_mut().spawn((Layout {
        width: Size::Px(VIEW[0]),
        height: Size::Px(VIEW[1]),
        ..Layout::column()
    },));
    set_parent(app.world_mut(), frame, host);
    let h = mount(&mut app, frame, value);
    (app, frame, h)
}

fn mount(app: &mut App, frame: Entity, value: ZoomPan) -> ImageZoomHandle {
    let h = ImageZoom::mount(
        app.world_mut(),
        frame,
        UiId(1),
        ImageZoomProps::new("Dunes", 7, IMAGE),
        value,
    )
    .unwrap();
    app.update();
    app.update();
    h
}

fn changes(app: &App) -> Vec<(ZoomPan, bool)> {
    events::<ZoomChanged>(app.world())
        .iter()
        .map(|c| (c.view, c.committed))
        .collect()
}

fn pointer(app: &mut App, at: [f32; 2], down: bool, pressed: bool) {
    let i = app.world_mut().resource_mut::<Input>().unwrap();
    i.pointer.position = at;
    i.pointer.down = down;
    i.pointer.pressed = pressed;
    i.pointer.released = !down && !pressed;
    i.pointer.button = PointerButton::Left;
    i.pointer.press_at = pressed.then_some(at);
    app.update();
}

fn wheel(app: &mut App, at: [f32; 2], scroll: [f32; 2], ctrl: bool) {
    let i = app.world_mut().resource_mut::<Input>().unwrap();
    i.pointer.position = at;
    i.scroll = scroll;
    i.ctrl = ctrl;
    app.update();
    let i = app.world_mut().resource_mut::<Input>().unwrap();
    i.ctrl = false;
}

#[test]
fn a_small_image_fits_at_actual_pixels_instead_of_stretching() {
    let small = [40., 30.];
    assert!(close(ZoomPan::fit_scale(VIEW, small), 1.0));
    assert!(close(ZoomPan::actual_pixels(VIEW, small), 1.0), "1 is fit");
    let (rect, uv) = ZoomPan::FIT.placement(VIEW, small);
    // Centred at its own size, whole.
    assert_eq!((rect.w, rect.h), (40., 30.));
    assert!(close(rect.x + rect.w * 0.5, VIEW[0] * 0.5));
    assert!(close(rect.y + rect.h * 0.5, VIEW[1] * 0.5));
    assert_eq!(uv, [0., 0., 1., 1.]);
    // Zooming in still magnifies it.
    let z = ZoomPan::FIT.zoomed_at(2.0, [VIEW[0] * 0.5, VIEW[1] * 0.5], VIEW, small, 8.);
    assert!(close(z.zoom, 2.0));
}

#[test]
fn fit_contains_the_image_and_crops_nothing() {
    let (rect, uv) = ZoomPan::FIT.placement(VIEW, IMAGE);
    assert_eq!((rect.x, rect.y, rect.w, rect.h), (100., 0., 200., 200.));
    assert_eq!(uv, [0., 0., 1., 1.]);
    assert!(close(ZoomPan::fit_scale(VIEW, IMAGE), 0.25));
    assert!(close(ZoomPan::actual_pixels(VIEW, IMAGE), 4.0));
    // Panning at fit has nowhere to go.
    assert_eq!(
        ZoomPan::FIT.panned([50., 50.], VIEW, IMAGE, 8.),
        ZoomPan::FIT
    );
}

#[test]
fn zooming_about_a_point_keeps_it_under_the_pointer_and_clamps() {
    let at = [220., 80.];
    let before = ZoomPan::FIT.image_at(at, VIEW, IMAGE);
    let zoomed = ZoomPan::FIT.zoomed_at(3.0, at, VIEW, IMAGE, 8.);
    assert!(close(zoomed.zoom, 3.0));
    let after = zoomed.image_at(at, VIEW, IMAGE);
    assert!(
        close(before[0], after[0]) && close(before[1], after[1]),
        "{before:?} {after:?}"
    );
    // Zoomed in, the crop fills the viewport and stays inside the texture.
    let (rect, uv) = zoomed.placement(VIEW, IMAGE);
    assert_eq!((rect.x, rect.y, rect.w, rect.h), (0., 0., 400., 200.));
    assert!(uv.iter().all(|v| (0.0..=1.0).contains(v)));
    assert!(close(
        (uv[2] - uv[0]) * 800. * zoomed.scale(VIEW, IMAGE),
        400.
    ));
    // Limits: never below fit or above the maximum; panning stops at edges.
    assert_eq!(zoomed.zoomed_at(0.01, at, VIEW, IMAGE, 8.), ZoomPan::FIT);
    assert!(close(zoomed.zoomed_at(100., at, VIEW, IMAGE, 8.).zoom, 8.));
    let far = zoomed.panned([1e6, 1e6], VIEW, IMAGE, 8.);
    let (rect, uv) = far.placement(VIEW, IMAGE);
    assert_eq!((rect.x, rect.y), (0., 0.));
    assert!(close(uv[0], 0.) && close(uv[1], 0.));
    let junk = ZoomPan {
        zoom: f32::NAN,
        center: [f32::INFINITY, -3.],
    };
    assert_eq!(junk.clamped(VIEW, IMAGE, 8.), ZoomPan::FIT);
}

#[test]
fn the_viewer_shows_the_mounted_view_and_adopts_only_a_new_one() {
    let (mut app, frame, h) = setup(ZoomPan::FIT);
    let w = app.world();
    let r = *w.get::<Rect>(h.image).unwrap();
    assert_eq!((r.x, r.y, r.w, r.h), (120., 20., 200., 200.));
    assert_eq!(w.get::<ImageView>(h.image).unwrap().image, 7);
    let spoken = w.get::<Semantics>(h.root).and_then(|s| s.name.clone());
    assert_eq!(spoken.as_deref(), Some("Dunes, 25%"));

    let two = ZoomPan {
        zoom: 4.0,
        center: [0.3, 0.5],
    };
    let again = mount(&mut app, frame, two);
    assert_eq!(again, h, "remount keeps the same entities");
    assert_eq!(h.view(app.world()).unwrap(), two);
    // The user moves; remounting the same host value leaves that alone.
    pointer(&mut app, [200., 100.], true, true);
    pointer(&mut app, [240., 100.], true, false);
    pointer(&mut app, [240., 100.], false, false);
    let moved = h.view(app.world()).unwrap();
    assert!(moved.center[0] < 0.3);
    mount(&mut app, frame, two);
    assert_eq!(h.view(app.world()).unwrap(), moved);
    mount(&mut app, frame, ZoomPan::FIT);
    assert_eq!(h.view(app.world()).unwrap(), ZoomPan::FIT);

    h.destroy(app.world_mut()).unwrap();
    assert_eq!(h.view(app.world()), Err(UiError::Stale));
}

#[test]
fn dragging_pans_live_and_commits_on_release() {
    let (mut app, _, h) = setup(ZoomPan {
        zoom: 4.0,
        center: [0.5, 0.5],
    });
    pointer(&mut app, [220., 120.], true, true);
    assert!(
        changes(&app).is_empty(),
        "a press alone does not change the view"
    );
    pointer(&mut app, [180., 100.], true, false);
    let live = changes(&app);
    assert_eq!(live.len(), 1);
    assert!(!live[0].1);
    // One image pixel per point at 4x: 40 points left is 40/800 across.
    assert!(close(live[0].0.center[0], 0.55) && close(live[0].0.center[1], 0.525));
    assert_eq!(
        app.world().resource::<CursorStyle>(),
        Some(&CursorStyle::Grabbing)
    );
    pointer(&mut app, [180., 100.], false, false);
    assert_eq!(changes(&app), vec![(live[0].0, true)]);
    assert_eq!(h.view(app.world()).unwrap(), live[0].0);
    assert_eq!(
        app.world().resource::<Focus>().and_then(|f| f.entity),
        Some(h.root)
    );
}

#[test]
fn ctrl_wheel_zooms_about_the_pointer_and_plain_wheel_pans_once_zoomed() {
    let (mut app, _, h) = setup(ZoomPan::FIT);
    // At fit a plain wheel is left for scrolling ancestors.
    wheel(&mut app, [220., 120.], [0., 30.], false);
    assert!(changes(&app).is_empty());
    let at = [240., 100.];
    let local = [at[0] - 20., at[1] - 20.];
    let anchor = ZoomPan::FIT.image_at(local, VIEW, IMAGE);
    wheel(&mut app, at, [0., -200.], true);
    let view = h.view(app.world()).unwrap();
    assert!(close(view.zoom, 1.0f32.exp()), "{view:?}");
    let under = view.image_at(local, VIEW, IMAGE);
    assert!(close(anchor[0], under[0]) && close(anchor[1], under[1]));
    assert_eq!(changes(&app), vec![(view, true)]);
    // Zoomed in, the wheel moves the image instead.
    wheel(&mut app, at, [0., 20.], false);
    let panned = h.view(app.world()).unwrap();
    assert!(panned.center[1] > view.center[1]);
    assert_eq!(panned.zoom, view.zoom);
}

#[test]
fn pinch_zooms_about_the_pointer() {
    let (mut app, _, h) = setup(ZoomPan::FIT);
    app.world_mut()
        .resource_mut::<Input>()
        .unwrap()
        .pointer
        .position = [220., 120.];
    send(app.world_mut(), Gesture::pinch(GesturePhase::Changed, 1.0));
    app.update();
    assert!(close(h.view(app.world()).unwrap().zoom, 2.0));
    send(app.world_mut(), Gesture::pinch(GesturePhase::Ended, 0.0));
    app.update();
    let ended = changes(&app);
    assert!(ended.last().is_some_and(|c| c.1), "{ended:?}");
}

fn touch(app: &mut App, id: u64, at: [f32; 2], phase: ContactPhase) {
    let mut pointers = app
        .world()
        .resource::<Pointers>()
        .cloned()
        .unwrap_or_default();
    pointers.end_frame();
    pointers.apply(ContactUpdate {
        id,
        kind: PointerKind::Touch,
        position: at,
        pressure: None,
        tilt: None,
        twist: None,
        buttons: PointerButtons::default(),
        button: PointerButton::Left,
        phase,
        time: Default::default(),
    });
    app.world_mut().insert_resource(pointers);
}

#[test]
fn touch_pinch_follows_the_fingers_not_the_mouse() {
    let (mut app, _, h) = setup(ZoomPan::FIT);
    // The mouse rests outside the viewer; the fingers are over its top edge.
    app.world_mut()
        .resource_mut::<Input>()
        .unwrap()
        .pointer
        .position = [500., 500.];
    touch(&mut app, 10, [200., 30.], ContactPhase::Start);
    touch(&mut app, 11, [240., 50.], ContactPhase::Start);
    send(app.world_mut(), Gesture::pinch(GesturePhase::Started, 0.0));
    app.update();
    send(app.world_mut(), Gesture::pinch(GesturePhase::Changed, 1.0));
    app.update();
    let view = h.view(app.world()).unwrap();
    assert!(close(view.zoom, 2.0), "{view:?}");
    assert!(view.center[1] < 0.5, "anchored above centre: {view:?}");
    // Fingers lift; the end still reaches the viewer the pinch started on.
    touch(&mut app, 10, [200., 30.], ContactPhase::End);
    touch(&mut app, 11, [240., 50.], ContactPhase::End);
    send(app.world_mut(), Gesture::pinch(GesturePhase::Ended, 0.0));
    app.update();
    assert!(changes(&app).last().is_some_and(|c| c.1));
}

#[test]
fn a_sliding_pinch_keeps_the_image_under_the_fingers() {
    let start = ZoomPan {
        zoom: 4.0,
        center: [0.5, 0.5],
    };
    let (mut app, _, h) = setup(start);
    let mut gestures = GestureState::new();
    let mut step = |app: &mut App, a: [f32; 2], b: [f32; 2], phase: ContactPhase| {
        touch(app, 10, a, phase);
        touch(app, 11, b, phase);
        let pointers = app.world().resource::<Pointers>().cloned().unwrap();
        for g in gestures.update(&pointers) {
            send(app.world_mut(), g);
        }
        app.update();
    };
    // Viewer-local midpoint (160, 100), then the right finger slides out
    // so the span doubles and the midpoint moves to (200, 100).
    step(&mut app, [140., 120.], [220., 120.], ContactPhase::Start);
    let held = start.image_at([160., 100.], VIEW, IMAGE);
    step(&mut app, [140., 120.], [300., 120.], ContactPhase::Move);
    let view = h.view(app.world()).unwrap();
    assert!(close(view.zoom, 8.0), "{view:?}");
    let under = view.image_at([200., 100.], VIEW, IMAGE);
    assert!(
        close(under[0], held[0]) && close(under[1], held[1]),
        "{held:?} {under:?}"
    );
}

#[test]
fn double_click_toggles_between_fit_and_a_closer_look() {
    let (mut app, _, h) = setup(ZoomPan::FIT);
    let click = |app: &mut App| {
        pointer(app, [220., 120.], true, true);
        pointer(app, [220., 120.], false, false);
    };
    click(&mut app);
    click(&mut app);
    // Actual pixels (4x) is closer than 2x here.
    assert!(close(h.view(app.world()).unwrap().zoom, 4.0));
    click(&mut app);
    click(&mut app);
    assert_eq!(h.view(app.world()).unwrap(), ZoomPan::FIT);
}

#[test]
fn keys_zoom_fit_show_actual_pixels_and_pan() {
    let (mut app, _, h) = setup(ZoomPan::FIT);
    request_focus(app.world_mut(), h.root);
    let key = |app: &mut App, k: KeyEvent| {
        app.world_mut().resource_mut::<Input>().unwrap().keys = vec![k];
        app.update();
    };
    key(&mut app, KeyEvent::character('=', Modifiers::default()));
    assert!(close(h.view(app.world()).unwrap().zoom, 1.25));
    key(&mut app, KeyEvent::character('1', Modifiers::default()));
    assert!(close(h.view(app.world()).unwrap().zoom, 4.0));
    let before = h.view(app.world()).unwrap();
    key(
        &mut app,
        KeyEvent::named(NamedKey::ArrowRight, Modifiers::default()),
    );
    let after = h.view(app.world()).unwrap();
    assert!(close(after.center[0] - before.center[0], 40. / 800.));
    key(&mut app, KeyEvent::character('-', Modifiers::default()));
    assert!(close(h.view(app.world()).unwrap().zoom, 4.0 / 1.25));
    key(&mut app, KeyEvent::character('0', Modifiers::default()));
    assert_eq!(h.view(app.world()).unwrap(), ZoomPan::FIT);
    assert!(changes(&app).iter().all(|c| c.1));
}
