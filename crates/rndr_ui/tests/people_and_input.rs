//! `Avatar`, `AvatarGroup`, `ShortcutRecorder`, `TextArea`, and the
//! composer's multi-line draft.
use rndr_core::*;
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

fn keys(app: &mut App, events: Vec<KeyEvent>) {
    app.world_mut().resource_mut::<Input>().unwrap().keys = events;
    app.update();
}

fn primary() -> Modifiers {
    Modifiers {
        super_key: cfg!(target_os = "macos"),
        ctrl: !cfg!(target_os = "macos"),
        ..Default::default()
    }
}

fn spoken(app: &App, e: Entity) -> String {
    app.world()
        .get::<Semantics>(e)
        .and_then(|s| s.name.clone())
        .unwrap_or_default()
}

#[test]
fn an_avatar_shows_initials_status_and_reads_as_one_image() {
    let (mut app, host) = setup();
    let h = Avatar::mount(
        app.world_mut(),
        host,
        UiId(1),
        AvatarProps::new("Ana Lima")
            .size(40.)
            .status(AvatarStatus::Online),
    )
    .unwrap();
    app.update();
    let w = app.world();
    assert_eq!(spoken(&app, h.root), "Ana Lima, online");
    let kids = children_of(w, h.root);
    assert!(kids
        .iter()
        .any(|e| w.get::<Label>(*e).is_some_and(|l| l.text == "AL")));
    assert_eq!(kids.len(), 2, "initials and a status dot");
    let r = w.get::<Rect>(h.root).unwrap();
    assert_eq!((r.w, r.h), (40., 40.));
    let tree = access_tree(w);
    assert_eq!(
        tree.nodes
            .iter()
            .filter(|n| n.name.starts_with("Ana"))
            .count(),
        1
    );
    // Remounting without a status drops the dot; a blank name is refused.
    Avatar::mount(app.world_mut(), host, UiId(1), AvatarProps::new("Ana Lima")).unwrap();
    app.update();
    assert_eq!(children_of(app.world(), h.root).len(), 1);
    assert_eq!(
        Avatar::mount(app.world_mut(), host, UiId(2), AvatarProps::new("  ")).err(),
        Some(UiError::InvalidProps)
    );
    h.destroy(app.world_mut()).unwrap();
    assert!(!app.world().is_alive(h.root));
}

#[test]
fn a_group_overlaps_faces_and_counts_the_rest() {
    let (mut app, host) = setup();
    let people: Vec<_> = ["Ana Lima", "Ben Ito", "Caro Diaz", "Dee Moss", "Eli Park"]
        .into_iter()
        .map(AvatarProps::new)
        .collect();
    let h = AvatarGroup::mount(app.world_mut(), host, UiId(1), &people, 3, 32.).unwrap();
    app.update();
    let w = app.world();
    assert_eq!(
        spoken(&app, h.root),
        "Ana Lima, Ben Ito, Caro Diaz and 2 others"
    );
    let kids = children_of(w, h.root);
    assert_eq!(kids.len(), 4, "three faces and a +2 chip");
    let xs: Vec<f32> = kids.iter().map(|e| w.get::<Rect>(*e).unwrap().x).collect();
    assert!(
        xs.windows(2).all(|p| p[1] - p[0] > 0. && p[1] - p[0] < 32.),
        "overlap: {xs:?}"
    );
    let chip = kids[3];
    assert_eq!(w.get::<Label>(children_of(w, chip)[0]).unwrap().text, "+2");
    let two = AvatarGroup::mount(app.world_mut(), host, UiId(2), &people[..2], 3, 32.).unwrap();
    assert_eq!(spoken(&app, two.root), "Ana Lima and Ben Ito");
    assert_eq!(
        AvatarGroup::mount(app.world_mut(), host, UiId(3), &[], 3, 32.).err(),
        Some(UiError::InvalidProps)
    );
}

fn recorded(app: &App) -> Vec<Option<Keystroke>> {
    events::<ShortcutRecorded>(app.world())
        .iter()
        .map(|e| e.shortcut)
        .collect()
}

#[test]
fn the_recorder_captures_a_modified_chord_and_hands_it_to_the_host() {
    let (mut app, host) = setup();
    let h =
        ShortcutRecorder::mount(app.world_mut(), host, UiId(1), "Toggle sidebar", None).unwrap();
    app.update();
    assert_eq!(spoken(&app, h.root), "Toggle sidebar, not set");
    try_activate(app.world_mut(), h.root);
    app.update();
    assert!(h.is_recording(app.world()));
    assert!(app.world().has::<RecordsKeys>(h.root));
    assert_eq!(
        app.world().resource::<Focus>().unwrap().entity,
        Some(h.root)
    );
    // A bare letter is not a shortcut: still recording, nothing sent.
    keys(
        &mut app,
        vec![KeyEvent::character('k', Modifiers::default())],
    );
    assert!(h.is_recording(app.world()));
    assert!(recorded(&app).is_empty());
    // Events are readable for the frame that sends them.
    keys(&mut app, vec![KeyEvent::character('k', primary())]);
    let got = recorded(&app);
    assert_eq!(got.len(), 1);
    let stroke = got[0].unwrap();
    assert!(stroke.primary);
    let platform = platform_of(app.world());
    assert!(stroke.matches(&KeyEvent::character('k', primary()), platform));
    assert!(!h.is_recording(app.world()));
    assert!(!app.world().has::<RecordsKeys>(h.root));
    // The host keeps it; the recorder shows it as chips.
    ShortcutRecorder::mount(
        app.world_mut(),
        host,
        UiId(1),
        "Toggle sidebar",
        Some(stroke),
    )
    .unwrap();
    app.update();
    assert!(spoken(&app, h.root).starts_with("Toggle sidebar, "));
    assert!(!spoken(&app, h.root).ends_with("not set"));
}

#[test]
fn escape_cancels_backspace_clears_and_leaving_stops_recording() {
    let (mut app, host) = setup();
    let other = app.world_mut().spawn((
        Layout {
            width: Size::Px(40.),
            height: Size::Px(30.),
            ..Layout::column()
        },
        Focusable,
        Button::new("other"),
    ));
    set_parent(app.world_mut(), other, host);
    let h = ShortcutRecorder::mount(app.world_mut(), host, UiId(1), "Search", None).unwrap();
    app.update();
    try_activate(app.world_mut(), h.root);
    app.update();
    keys(
        &mut app,
        vec![KeyEvent::named(NamedKey::Escape, Modifiers::default())],
    );
    assert!(!h.is_recording(app.world()));
    assert!(recorded(&app).is_empty(), "cancel sends nothing");
    try_activate(app.world_mut(), h.root);
    app.update();
    keys(
        &mut app,
        vec![KeyEvent::named(NamedKey::Backspace, Modifiers::default())],
    );
    assert_eq!(recorded(&app), vec![None]);
    try_activate(app.world_mut(), h.root);
    app.update();
    request_focus(app.world_mut(), other);
    app.update();
    assert!(!h.is_recording(app.world()));
    assert!(!app.world().has::<RecordsKeys>(h.root));
}

#[test]
fn a_text_area_takes_newlines_and_grows_to_its_line_limit() {
    let (mut app, host) = setup();
    let h = TextArea::mount(
        app.world_mut(),
        host,
        UiId(1),
        TextAreaProps::new("Notes")
            .placeholder("Write something…")
            .lines(2, 4),
    )
    .unwrap();
    app.update();
    app.update();
    let short = app.world().get::<Rect>(h.field).unwrap().h;
    request_focus(app.world_mut(), h.field);
    app.update();
    keys(
        &mut app,
        vec![KeyEvent::character('a', Modifiers::default())],
    );
    keys(
        &mut app,
        vec![KeyEvent::named(NamedKey::Enter, Modifiers::default())],
    );
    keys(
        &mut app,
        vec![KeyEvent::character('b', Modifiers::default())],
    );
    app.update();
    assert_eq!(h.text(app.world()).unwrap(), "a\nb");
    assert!(
        events::<Submitted>(app.world()).is_empty(),
        "Enter is a newline"
    );
    let height = |app: &mut App, text: &str| {
        h.set_text(app.world_mut(), text).unwrap();
        app.update();
        app.update();
        app.world().get::<Rect>(h.field).unwrap().h
    };
    let three = height(&mut app, "1\n2\n3");
    let six = height(&mut app, "1\n2\n3\n4\n5\n6");
    let eight = height(&mut app, "1\n2\n3\n4\n5\n6\n7\n8");
    assert!(
        three > short && six > three,
        "grows: {short} → {three} → {six}"
    );
    assert_eq!(six, eight, "stops at four lines, then scrolls");
    assert_eq!(spoken(&app, h.field), "Notes");
    assert_eq!(
        TextArea::mount(app.world_mut(), host, UiId(2), TextAreaProps::new(" ")).err(),
        Some(UiError::InvalidProps)
    );
}

#[test]
fn the_composer_takes_shift_enter_as_a_newline_and_sends_on_enter() {
    let (mut app, host) = setup();
    let c = Composer::mount(app.world_mut(), host, UiId(1), "Message", "Message…").unwrap();
    app.update();
    request_focus(app.world_mut(), c.field);
    app.update();
    keys(
        &mut app,
        vec![KeyEvent::character('h', Modifiers::default())],
    );
    keys(
        &mut app,
        vec![KeyEvent::named(
            NamedKey::Enter,
            Modifiers {
                shift: true,
                ..Default::default()
            },
        )],
    );
    keys(
        &mut app,
        vec![KeyEvent::character('i', Modifiers::default())],
    );
    app.update();
    assert_eq!(c.text(app.world()).unwrap(), "h\ni");
    assert!(events::<ComposerSubmitted>(app.world()).is_empty());
    keys(
        &mut app,
        vec![KeyEvent::named(NamedKey::Enter, Modifiers::default())],
    );
    app.update();
    let sent: Vec<String> = events::<ComposerSubmitted>(app.world())
        .iter()
        .map(|e| e.text.clone())
        .collect();
    assert_eq!(sent, vec!["h\ni".to_string()]);
}
