//! Floating surfaces under `SurfaceLighting::Scene` lift with a height the
//! scene light casts from, instead of fixed authored shadows.
use rndr_core::light;
use rndr_core::*;
use rndr_ui::menu::{open_menu_with, MenuAt, MenuEntry, MenuItem};
use rndr_ui::*;

fn app(theme: UiTheme) -> (App, Entity) {
    let mut app = App::new();
    app.add_plugin(UiPlugin);
    app.world_mut().insert_resource(InteractionMotion::snap());
    app.world_mut().insert_resource(Viewport::new(800.0, 600.0));
    app.world_mut().insert_resource(theme);
    let root = app.world_mut().spawn((Layout {
        width: Size::Px(800.0),
        height: Size::Px(600.0),
        ..Layout::column()
    },));
    (app, root)
}

fn menu(app: &mut App, root: Entity) -> Entity {
    let anchor = app.world_mut().spawn((Layout::column(), Focusable));
    set_parent(app.world_mut(), anchor, root);
    let menu = open_menu_with(
        app.world_mut(),
        anchor,
        MenuAt::Below,
        &[MenuEntry::from(MenuItem::new(1, "Lit"))],
        OverlayChrome::default(),
    )
    .unwrap();
    app.update();
    menu.root
}

fn scene() -> UiTheme {
    UiTheme {
        lighting: SurfaceLighting::Scene,
        ..UiTheme::default()
    }
}

#[test]
fn authored_lighting_keeps_fixed_shadows_and_no_height() {
    let (mut app, root) = app(UiTheme::default());
    let m = menu(&mut app, root);
    assert!(!app.world().get::<Shadows>(m).unwrap().0.is_empty());
    assert!(app.world().get::<light::Elevation>(m).is_none());
}

#[test]
fn scene_lighting_gives_overlays_and_dialogs_a_height_instead() {
    let (mut app, root) = app(scene());
    let m = menu(&mut app, root);
    assert!(app.world().get::<Shadows>(m).is_none());
    assert_eq!(
        app.world().get::<light::Elevation>(m).map(|e| e.0),
        Elevation::Overlay.height()
    );
    let anchor = app.world_mut().spawn((Layout::column(), Focusable));
    set_parent(app.world_mut(), anchor, root);
    let dialog = Dialog::new(app.world_mut(), anchor, "Lit dialog").unwrap();
    dialog.open(app.world_mut(), None).unwrap();
    app.update();
    let face = dialog.root;
    assert_eq!(
        app.world().get::<light::Elevation>(face).map(|e| e.0),
        Elevation::Dialog.height()
    );
    assert!(Elevation::Dialog.height() > Elevation::Overlay.height());
}

#[test]
fn high_contrast_and_switching_back_restore_authored_shadows() {
    let (mut app, root) = app(scene());
    let m = menu(&mut app, root);
    assert!(app.world().get::<light::Elevation>(m).is_some());
    for theme in [
        UiTheme {
            contrast: Contrast::High,
            ..scene()
        },
        UiTheme::default(),
    ] {
        app.world_mut().insert_resource(theme);
        app.update();
        let m = menu(&mut app, root);
        assert!(app.world().get::<light::Elevation>(m).is_none());
        assert!(!app.world().get::<Shadows>(m).unwrap().0.is_empty());
    }
}

#[test]
fn an_apps_own_height_survives_authored_lighting() {
    let (mut app, root) = app(UiTheme::default());
    let anchor = app.world_mut().spawn((Layout::column(), Focusable));
    set_parent(app.world_mut(), anchor, root);
    let dialog = Dialog::new(app.world_mut(), anchor, "Own height").unwrap();
    dialog.open(app.world_mut(), None).unwrap();
    app.update();
    app.world_mut().insert(dialog.root, light::Elevation(30.0));
    app.update();
    app.update();
    assert!(app.world().is_alive(dialog.root));
    assert_eq!(
        app.world()
            .get::<light::Elevation>(dialog.root)
            .map(|e| e.0),
        Some(30.0)
    );
}

#[test]
fn a_dialog_dims_what_is_behind_it_in_both_modes_and_a_menu_does_not() {
    for theme in [UiTheme::default(), scene()] {
        let (mut app, root) = app(theme);
        let m = menu(&mut app, root);
        let menu_scrim = app
            .world()
            .get::<Shadows>(m)
            .is_some_and(|s| s.0.iter().any(|s| s.spread > 1000.0));
        assert!(!menu_scrim, "a menu doesn't dim the page");
        let anchor = app.world_mut().spawn((Layout::column(), Focusable));
        set_parent(app.world_mut(), anchor, root);
        let dialog = Dialog::new(app.world_mut(), anchor, "Dim").unwrap();
        dialog.open(app.world_mut(), None).unwrap();
        app.update();
        let shadows = app
            .world()
            .get::<Shadows>(dialog.root)
            .expect("scrim")
            .0
            .clone();
        let scrim = shadows[0];
        assert!(scrim.spread > 1000.0 && scrim.blur == 0.0, "{scrim:?}");
        assert_eq!(
            Some(scrim.color),
            Elevation::Dialog.scrim(&UiTheme::default())
        );
    }
}
