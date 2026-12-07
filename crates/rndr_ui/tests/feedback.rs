//! Progress bars and rings, spinners and skeletons: accessibility, value
//! easing, busy loops and reduced motion.
use rndr_core::motion::{self, MotionSettings, Prop};
use rndr_core::*;
use rndr_ui::*;
use std::sync::Arc;
use std::time::Duration;

fn setup(reduced: bool) -> (App, Entity, Arc<ManualClock>) {
    let mut app = App::new();
    app.add_plugin(UiPlugin);
    let clock = Arc::new(ManualClock::new());
    app.set_clock(clock.clone());
    app.world_mut().insert_resource(Viewport::new(400., 300.));
    if reduced {
        app.world_mut().insert_resource(MotionSettings {
            reduced_motion: true,
            ..Default::default()
        });
    }
    let host = app.world_mut().spawn((Layout {
        width: Size::Px(300.),
        height: Size::Fill,
        gap: 10.,
        ..Layout::column()
    },));
    (app, host, clock)
}

fn run(app: &mut App, clock: &ManualClock, frames: u32) {
    for _ in 0..frames {
        app.update();
        clock.advance(Duration::from_millis(16));
    }
}

/// The widget's single moving child: bar fill, ring arc or shimmer band.
fn mark(app: &App, root: Entity) -> Entity {
    children_of(app.world(), root)
        .into_iter()
        .find(|c| !app.world().has::<Hidden>(*c))
        .unwrap()
}

#[test]
fn progress_is_announced_with_its_value_and_is_never_settable() {
    let (mut app, host, clock) = setup(false);
    let w = app.world_mut();
    let bar = ProgressBar::mount(w, host, UiId(1), "Uploading", Some(0.4)).unwrap();
    let busy = Spinner::mount(w, host, UiId(2), "Loading", 24.).unwrap();
    run(&mut app, &clock, 2);
    let w = app.world();
    for h in [bar, busy] {
        assert_eq!(
            w.get::<AccessMark>(h.root).map(|m| m.0),
            Some(AccessRole::ProgressIndicator)
        );
        assert!(!access_details(w, h.root).set_value);
    }
    assert_eq!(
        w.get::<NumericAccess>(bar.root).unwrap().value,
        0.4f32 as f64
    );
    assert!(
        w.get::<NumericAccess>(busy.root).is_none(),
        "busy has no value"
    );
    assert_eq!(
        w.get::<Semantics>(bar.root)
            .and_then(|s| s.name.clone())
            .as_deref(),
        Some("Uploading")
    );
    // Busy, then a value, then busy again: the value comes and goes.
    bar.set_value(app.world_mut(), None).unwrap();
    assert!(app.world().get::<NumericAccess>(bar.root).is_none());
    bar.set_value(app.world_mut(), Some(2.0)).unwrap();
    assert_eq!(bar.value(app.world()).unwrap(), Some(1.0), "clamped");
    assert_eq!(
        bar.set_value(app.world_mut(), Some(f32::NAN)),
        Err(UiError::InvalidProps)
    );
}

#[test]
fn bar_fill_eases_to_its_value_and_busy_loops_until_a_value_arrives() {
    let (mut app, host, clock) = setup(false);
    let bar = ProgressBar::mount(app.world_mut(), host, UiId(1), "Upload", Some(0.25)).unwrap();
    run(&mut app, &clock, 3);
    let fill = mark(&app, bar.root);
    let width = app.world().get::<Rect>(bar.root).unwrap().w;
    // The fill is the full width, slid left to leave `value` showing.
    let x = |app: &App| motion::value(app.world(), fill, Prop::X).unwrap();
    assert!((x(&app) + 0.75 * width).abs() < 0.5);
    bar.set_value(app.world_mut(), Some(0.75)).unwrap();
    run(&mut app, &clock, 3);
    let mid = x(&app);
    assert!(mid > -0.75 * width && mid < -0.25 * width, "easing: {mid}");
    run(&mut app, &clock, 40);
    assert!((x(&app) + 0.25 * width).abs() < 0.5);

    bar.set_value(app.world_mut(), None).unwrap();
    run(&mut app, &clock, 10);
    let a = x(&app);
    run(&mut app, &clock, 10);
    assert_ne!(a, x(&app), "busy segment keeps moving");
    assert!(motion::animating(app.world()));
    bar.set_value(app.world_mut(), Some(1.0)).unwrap();
    run(&mut app, &clock, 60);
    assert!(x(&app).abs() < 0.5, "full");
    assert!(!motion::animating(app.world()), "loop ended");
}

#[test]
fn ring_sweep_eases_and_spinner_rotates() {
    let (mut app, host, clock) = setup(false);
    let w = app.world_mut();
    let ring = ProgressRing::mount(w, host, UiId(1), "Sync", Some(0.2), 40.).unwrap();
    let spin = Spinner::mount(w, host, UiId(2), "Loading", 24.).unwrap();
    run(&mut app, &clock, 3);
    let sweep = |app: &App| {
        app.world()
            .get::<ArcStroke>(mark(app, ring.root))
            .unwrap()
            .sweep
    };
    assert!((sweep(&app) - 0.2).abs() < 1e-3);
    assert_eq!(
        app.world().get::<ArcStroke>(ring.root).map(|a| a.sweep),
        Some(1.0),
        "full track"
    );
    ring.set_value(app.world_mut(), Some(0.8)).unwrap();
    run(&mut app, &clock, 4);
    let mid = sweep(&app);
    assert!(mid > 0.2 && mid < 0.8, "easing: {mid}");
    run(&mut app, &clock, 40);
    assert!((sweep(&app) - 0.8).abs() < 1e-3);

    let arc = mark(&app, spin.root);
    let turn = |app: &App| motion::value(app.world(), arc, Prop::Rotate).unwrap_or(0.0);
    let a = turn(&app);
    run(&mut app, &clock, 5);
    assert_ne!(a, turn(&app));
}

#[test]
fn reduced_motion_holds_loops_still_and_jumps_values() {
    let (mut app, host, clock) = setup(true);
    let w = app.world_mut();
    let bar = ProgressBar::mount(w, host, UiId(1), "Upload", None).unwrap();
    let spin = Spinner::mount(w, host, UiId(2), "Loading", 24.).unwrap();
    let skeleton = Skeleton::mount(w, host, UiId(3), Size::Fill, 12.).unwrap();
    run(&mut app, &clock, 3);
    let still = |app: &mut App| {
        let marks: Vec<_> = [bar.root, spin.root]
            .into_iter()
            .map(|r| mark(app, r))
            .collect();
        let read = |app: &App| {
            marks
                .iter()
                .map(|m| {
                    (
                        motion::value(app.world(), *m, Prop::X),
                        motion::value(app.world(), *m, Prop::Rotate),
                    )
                })
                .collect::<Vec<_>>()
        };
        let before = read(app);
        run(app, &clock, 20);
        before == read(app)
    };
    assert!(still(&mut app));
    // The skeleton's built-in shimmer is drawn still.
    let shimmer = fx::drawn(
        app.world(),
        skeleton.root,
        0.0,
        motion::reduced_motion(app.world()),
    );
    assert!(shimmer.iter().any(|d| d.id == fx::SHIMMER && !d.moving));
    bar.set_value(app.world_mut(), Some(0.5)).unwrap();
    run(&mut app, &clock, 2);
    let width = app.world().get::<Rect>(bar.root).unwrap().w;
    let x = motion::value(app.world(), mark(&app, bar.root), Prop::X).unwrap();
    assert!((x + 0.5 * width).abs() < 0.5, "value jumps: {x}");
}

#[test]
fn skeletons_have_no_value_and_bad_props_are_rejected() {
    let (mut app, host, clock) = setup(false);
    let w = app.world_mut();
    let s = Skeleton::mount(w, host, UiId(1), Size::Px(120.), 14.).unwrap();
    assert_eq!(s.set_value(w, Some(0.5)), Err(UiError::InvalidProps));
    assert!(w.get::<AccessMark>(s.root).is_none(), "decorative");
    for bad in [
        ProgressBar::mount(w, host, UiId(2), " ", Some(0.5)).err(),
        ProgressBar::mount(w, host, UiId(3), "x", Some(f32::INFINITY)).err(),
        ProgressRing::mount(w, host, UiId(4), "x", None, 0.).err(),
        Skeleton::mount(w, host, UiId(5), Size::Fill, -1.).err(),
    ] {
        assert_eq!(bad, Some(UiError::InvalidProps));
    }
    // Remounting by key reuses the widget; a different kind under the key conflicts.
    let again = Skeleton::mount(w, host, UiId(1), Size::Px(80.), 14.).unwrap();
    assert_eq!(again, s);
    assert_eq!(
        ProgressBar::mount(w, host, UiId(1), "x", None).err(),
        Some(UiError::IdentityConflict)
    );
    run(&mut app, &clock, 2);
    s.destroy(app.world_mut()).unwrap();
    assert!(!app.world().is_alive(s.root));
}

#[test]
fn progress_takes_a_colour_of_its_own_and_gives_it_back() {
    let (mut app, host, clock) = setup(false);
    let w = app.world_mut();
    let bar = ProgressBar::mount(w, host, UiId(1), "Friction", Some(0.6)).unwrap();
    let ring = ProgressRing::mount(w, host, UiId(2), "Logic", Some(0.3), 40.).unwrap();
    let block = Skeleton::mount(w, host, UiId(3), Size::Fill, 12.).unwrap();
    run(&mut app, &clock, 2);
    let accent = UiTheme::default().color(Token::Accent);
    let fill = mark(&app, bar.root);
    let arc = mark(&app, ring.root);
    let arc_color = |app: &App| app.world().get::<ArcStroke>(arc).unwrap().color;
    assert_eq!(app.world().get::<Color>(fill), Some(&accent));
    assert_eq!(arc_color(&app), accent);

    let red = Color::rgb(0.9, 0.3, 0.3);
    let gold = Color::rgb(0.9, 0.8, 0.3);
    bar.set_tint(app.world_mut(), Some(red)).unwrap();
    ring.set_tint(app.world_mut(), Some(gold)).unwrap();
    run(&mut app, &clock, 1);
    assert_eq!(app.world().get::<Color>(fill), Some(&red));
    assert_eq!(arc_color(&app), gold);
    assert_eq!(bar.tint(app.world()).unwrap(), Some(red));
    // Its track takes a faint wash of the same colour.
    let track = |app: &App| *app.world().get::<Color>(bar.root).unwrap();
    assert_eq!(track(&app), red.with_alpha(0.22));
    // Remounting by key keeps it.
    ProgressBar::mount(app.world_mut(), host, UiId(1), "Friction", Some(0.6)).unwrap();
    run(&mut app, &clock, 1);
    assert_eq!(app.world().get::<Color>(fill), Some(&red));

    bar.set_tint(app.world_mut(), None).unwrap();
    run(&mut app, &clock, 1);
    assert_eq!(app.world().get::<Color>(fill), Some(&accent));
    let ink = UiTheme::default().color(Token::Text);
    assert_eq!(track(&app), ink.with_alpha(0.14), "a neutral track again");
    assert_eq!(
        block.set_tint(app.world_mut(), Some(red)),
        Err(UiError::InvalidProps)
    );
}
