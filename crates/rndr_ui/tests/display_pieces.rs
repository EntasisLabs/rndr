//! Badges, keyboard-shortcut chips and separators.
use rndr_core::*;
use rndr_ui::*;

fn setup() -> (App, Entity) {
    let mut app = App::new();
    app.add_plugin(UiPlugin);
    app.world_mut().insert_resource(Viewport::new(400., 300.));
    let host = app.world_mut().spawn((Layout {
        width: Size::Fill,
        height: Size::Fill,
        ..Layout::column()
    },));
    (app, host)
}

fn name(app: &App, e: Entity) -> Option<String> {
    app.world().get::<Semantics>(e).and_then(|s| s.name.clone())
}

#[test]
fn badges_are_capsule_labels_that_recolour_in_place() {
    let (mut app, host) = setup();
    let b = Badge::mount(app.world_mut(), host, UiId(1), "Synced", BadgeTone::Success).unwrap();
    app.update();
    app.update();
    assert_eq!(name(&app, b.root).as_deref(), Some("Synced"));
    let rect = *app.world().get::<Rect>(b.root).unwrap();
    assert_eq!(app.world().get::<Radius>(b.root).unwrap().0, rect.h * 0.5);
    let green = *app.world().get::<Color>(b.root).unwrap();
    assert!(green.a < 0.5, "a translucent tint");

    let again = Badge::mount(app.world_mut(), host, UiId(1), "Failed", BadgeTone::Danger).unwrap();
    assert_eq!(again, b);
    app.update();
    assert_eq!(name(&app, b.root).as_deref(), Some("Failed"));
    assert_ne!(*app.world().get::<Color>(b.root).unwrap(), green);
    assert_eq!(
        Badge::mount(app.world_mut(), host, UiId(2), "  ", BadgeTone::Neutral).err(),
        Some(UiError::InvalidProps)
    );
    b.destroy(app.world_mut()).unwrap();
    assert!(!app.world().is_alive(b.root));
}

#[test]
fn keybinds_draw_a_chip_per_key_and_spell_symbols_out() {
    let (mut app, host) = setup();
    let k = Keybind::mount(app.world_mut(), host, UiId(1), &["⇧", "⌘", "P"]).unwrap();
    app.update();
    assert_eq!(name(&app, k.root).as_deref(), Some("Shift Command P"));
    assert_eq!(children_of(app.world(), k.root).len(), 3);
    let first = children_of(app.world(), k.root)[0];
    // Same count: chips are relabelled in place.
    Keybind::mount(app.world_mut(), host, UiId(1), &["Ctrl", "Alt", "Del"]).unwrap();
    assert_eq!(children_of(app.world(), k.root)[0], first);
    assert_eq!(name(&app, k.root).as_deref(), Some("Ctrl Alt Del"));
    // A different count rebuilds them.
    Keybind::mount(app.world_mut(), host, UiId(1), &["⌘", "K"]).unwrap();
    app.update();
    assert_eq!(children_of(app.world(), k.root).len(), 2);
    assert!(!app.world().is_alive(first));
    for bad in [&[][..], &["⌘", ""][..]] {
        assert_eq!(
            Keybind::mount(app.world_mut(), host, UiId(2), bad).err(),
            Some(UiError::InvalidProps)
        );
    }
}

#[test]
fn separators_fill_their_axis() {
    let (mut app, host) = setup();
    let row = app.world_mut().spawn((Layout {
        width: Size::Fill,
        height: Size::Px(30.),
        ..Layout::row()
    },));
    set_parent(app.world_mut(), row, host);
    let line = separator(app.world_mut(), host).unwrap();
    let upright = vertical_separator(app.world_mut(), row).unwrap();
    app.update();
    let line = *app.world().get::<Rect>(line).unwrap();
    let upright = *app.world().get::<Rect>(upright).unwrap();
    assert_eq!((line.w, line.h), (400., 1.));
    assert_eq!((upright.w, upright.h), (1., 30.));
}
