//! `SegmentedControl` and `Composer`.
use rndr_core::*;
use rndr_ui::selection::{OptionId, SelectOption, SelectionChange, SelectionProps, SelectionValue};
use rndr_ui::*;

fn setup() -> (App, Entity) {
    let mut app = App::new();
    app.add_plugin(UiPlugin);
    app.world_mut().insert_resource(InteractionMotion::snap());
    app.world_mut().insert_resource(Viewport::new(600., 400.));
    let host = app.world_mut().spawn((Layout {
        width: Size::Fill,
        height: Size::Fill,
        gap: 12.,
        ..Layout::column()
    },));
    (app, host)
}

fn options() -> Vec<SelectOption> {
    vec![
        SelectOption::new(1, "Chat"),
        SelectOption::new(2, "Work"),
        SelectOption::new(3, "Explore"),
    ]
}

fn tabs(app: &mut App, host: Entity, selected: u64) -> SegmentedHandle {
    SegmentedControl::mount(
        app.world_mut(),
        host,
        UiId(1),
        SelectionProps::new("Mode"),
        &options(),
        Some(OptionId(selected)),
    )
    .unwrap()
}

fn key(app: &mut App, k: NamedKey) {
    app.world_mut().resource_mut::<Input>().unwrap().keys =
        vec![KeyEvent::named(k, Modifiers::default())];
    app.update();
}

fn requests(app: &App) -> Vec<SelectionValue> {
    events::<SelectionChange>(app.world())
        .iter()
        .map(|c| c.value.clone())
        .collect()
}

/// The visible glass pill under the segments.
fn pill(app: &App, root: Entity) -> Option<Rect> {
    let mut stack = vec![root];
    while let Some(e) = stack.pop() {
        stack.extend(children_of(app.world(), e));
        if e != root && app.world().has::<SurfaceAppearance>(e) {
            return (!app.world().has::<Hidden>(e)).then(|| *app.world().get::<Rect>(e).unwrap());
        }
    }
    None
}

#[test]
fn segments_size_the_capsule_and_the_pill_follows_the_accepted_value() {
    let (mut app, host) = setup();
    let t = tabs(&mut app, host, 1);
    for _ in 0..3 {
        app.update();
    }
    let w = app.world();
    assert_eq!(
        w.get::<SelectionAccess>(t.root).map(|a| a.role),
        Some(AccessRole::RadioGroup)
    );
    let seg = |id| t.option(w, OptionId(id)).unwrap().unwrap();
    let root = *w.get::<Rect>(t.root).unwrap();
    let last = *w.get::<Rect>(seg(3)).unwrap();
    assert!(
        root.w > 0.0 && last.x + last.w <= root.x + root.w + 0.5,
        "capsule hugs segments"
    );
    let chat = *w.get::<Rect>(seg(1)).unwrap();
    assert!((pill(&app, t.root).unwrap().x - chat.x).abs() < 0.5);
    assert_eq!(w.get::<TabStop>(seg(1)).map(|s| s.0), Some(true));
    assert_eq!(w.get::<TabStop>(seg(2)).map(|s| s.0), Some(false));

    let explore = seg(3);
    try_activate(app.world_mut(), explore);
    app.update();
    assert_eq!(
        requests(&app),
        vec![SelectionValue::Selected(vec![OptionId(3)])]
    );
    assert_eq!(
        t.selected(app.world()).unwrap(),
        Some(OptionId(1)),
        "host owns it"
    );
    tabs(&mut app, host, 3);
    for _ in 0..3 {
        app.update();
    }
    let explore_rect = *app.world().get::<Rect>(explore).unwrap();
    assert!((pill(&app, t.root).unwrap().x - explore_rect.x).abs() < 0.5);

    // Right from the last segment wraps to the first and requests it.
    request_focus(app.world_mut(), explore);
    app.update();
    key(&mut app, NamedKey::ArrowRight);
    assert_eq!(
        app.world().resource::<Focus>().and_then(|f| f.entity),
        Some(t.option(app.world(), OptionId(1)).unwrap().unwrap())
    );
    assert_eq!(
        requests(&app).last(),
        Some(&SelectionValue::Selected(vec![OptionId(1)]))
    );
    assert_eq!(
        SegmentedControl::mount(
            app.world_mut(),
            host,
            UiId(2),
            SelectionProps::new("Empty"),
            &[],
            None
        )
        .err(),
        Some(UiError::InvalidProps)
    );
}

fn sent(app: &App) -> Vec<String> {
    events::<ComposerSubmitted>(app.world())
        .iter()
        .map(|e| e.text.clone())
        .collect()
}

#[test]
fn composer_sends_on_enter_or_the_button_and_clears_its_draft() {
    let (mut app, host) = setup();
    let c = Composer::mount(app.world_mut(), host, UiId(1), "Message", "Message…").unwrap();
    app.update();
    assert_eq!(
        app.world()
            .get::<Semantics>(c.field)
            .and_then(|s| s.name.clone())
            .as_deref(),
        Some("Message")
    );
    // Nothing to send: the button is unavailable.
    assert!(!access_details(app.world(), c.send).activate);
    c.set_text(app.world_mut(), "   ").unwrap();
    app.update();
    assert!(!access_details(app.world(), c.send).activate, "blank");
    assert!(sent(&app).is_empty(), "set_text does not send");

    c.set_text(app.world_mut(), "Hello").unwrap();
    app.update();
    assert!(access_details(app.world(), c.send).activate);
    try_activate(app.world_mut(), c.send);
    app.update();
    assert_eq!(sent(&app), vec!["Hello".to_string()]);
    assert_eq!(c.text(app.world()).unwrap(), "");

    c.set_text(app.world_mut(), "Again").unwrap();
    request_focus(app.world_mut(), c.field);
    app.update();
    key(&mut app, NamedKey::Enter);
    app.update();
    assert_eq!(sent(&app), vec!["Again".to_string()]);
    assert_eq!(c.text(app.world()).unwrap(), "");
    assert_eq!(
        Composer::mount(app.world_mut(), host, UiId(2), " ", "x").err(),
        Some(UiError::InvalidProps)
    );
}
