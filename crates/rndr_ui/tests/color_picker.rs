//! `ColorPicker` and `ColorWell`.
use rndr_core::*;
use rndr_ui::*;

fn setup() -> (App, Entity) {
    let mut app = App::new();
    app.add_plugin(UiPlugin);
    app.world_mut().insert_resource(InteractionMotion::snap());
    app.world_mut().insert_resource(Viewport::new(600., 600.));
    let host = app.world_mut().spawn((Layout {
        width: Size::Fill,
        height: Size::Fill,
        padding: 20.,
        gap: 12.,
        ..Layout::column()
    },));
    (app, host)
}

const PINK: Color = Color::rgb(0.96, 0.42, 0.62);
const GREEN: Color = Color::rgb(0.0, 1.0, 0.0);

fn picker(app: &mut App, host: Entity, value: Color) -> ColorPickerHandle {
    let h = ColorPicker::mount(
        app.world_mut(),
        host,
        UiId(1),
        ColorPickerProps::new("Brand").swatches([GREEN, PINK]),
        value,
    )
    .unwrap();
    app.update();
    app.update();
    h
}

fn changes(app: &App) -> Vec<(String, bool)> {
    events::<ColorChanged>(app.world())
        .iter()
        .map(|c| (color_hex(c.color), c.committed))
        .collect()
}

fn pointer(app: &mut App, at: [f32; 2], down: bool, pressed: bool, released: bool) {
    let i = app.world_mut().resource_mut::<Input>().unwrap();
    i.pointer.position = at;
    i.pointer.down = down;
    i.pointer.pressed = pressed;
    i.pointer.released = released;
    i.pointer.button = PointerButton::Left;
    if pressed {
        i.pointer.press_at = Some(at);
    }
    app.update();
}

fn rect(app: &App, e: Entity) -> Rect {
    *app.world().get::<Rect>(e).unwrap()
}

fn spoken(app: &App, e: Entity) -> String {
    app.world()
        .get::<Semantics>(e)
        .and_then(|s| s.name.clone())
        .unwrap_or_default()
}

#[test]
fn the_panel_shows_the_mounted_colour_and_names_its_parts() {
    let (mut app, host) = setup();
    let h = picker(&mut app, host, PINK);
    let w = app.world();
    assert_eq!(color_hex(h.color(w).unwrap()), color_hex(PINK));
    assert_eq!(w.get::<Label>(h.hex).unwrap().text, color_hex(PINK));
    assert_eq!(spoken(&app, h.root), "Brand");
    assert!(spoken(&app, h.square).starts_with("Saturation "));
    assert!(spoken(&app, h.hue).starts_with("Hue "));
    assert_eq!(
        w.get::<fx::ColorField>(h.square),
        Some(&fx::ColorField::SaturationValue {
            hue: h.hsv(w).unwrap().h
        })
    );
    assert_eq!(
        ColorPicker::mount(
            app.world_mut(),
            host,
            UiId(2),
            ColorPickerProps::new(" "),
            PINK
        )
        .err(),
        Some(UiError::InvalidProps)
    );
}

#[test]
fn dragging_the_square_reports_live_changes_then_commits_on_release() {
    let (mut app, host) = setup();
    let h = picker(&mut app, host, PINK);
    let sq = rect(&app, h.square);
    // Top-right corner: full saturation and brightness at the current hue.
    let at = [sq.x + sq.w - 0.5, sq.y + 0.5];
    pointer(&mut app, at, true, true, false);
    let live = changes(&app);
    assert!(!live.is_empty() && live.iter().all(|(_, c)| !c), "{live:?}");
    let hsv = h.hsv(app.world()).unwrap();
    assert!(hsv.s > 0.99 && hsv.v > 0.99);
    assert_eq!(
        app.world().resource::<Focus>().unwrap().entity,
        Some(h.square)
    );
    // Drag to the bottom edge: brightness falls to zero, hue is kept.
    let hue = hsv.h;
    pointer(
        &mut app,
        [sq.x + sq.w * 0.5, sq.y + sq.h + 20.],
        true,
        false,
        false,
    );
    let hsv = h.hsv(app.world()).unwrap();
    assert_eq!(hsv.v, 0.0);
    assert_eq!(hsv.h, hue, "a black draft keeps its hue");
    pointer(
        &mut app,
        [sq.x + sq.w * 0.5, sq.y + sq.h + 20.],
        false,
        false,
        true,
    );
    assert_eq!(
        changes(&app).last().map(|c| c.1),
        Some(true),
        "release commits"
    );
}

#[test]
fn the_hue_strip_drags_and_steps_with_the_arrow_keys() {
    let (mut app, host) = setup();
    let h = picker(&mut app, host, PINK);
    let strip = rect(&app, h.hue);
    pointer(
        &mut app,
        [strip.x + strip.w * 0.5, strip.y + strip.h * 0.5],
        true,
        true,
        false,
    );
    pointer(
        &mut app,
        [strip.x + strip.w * 0.5, strip.y + strip.h * 0.5],
        false,
        false,
        true,
    );
    let hue = h.hsv(app.world()).unwrap().h;
    assert!((hue - 180.0).abs() < 2.0, "{hue}");
    let key = |app: &mut App, k: NamedKey, shift: bool| {
        app.world_mut().resource_mut::<Input>().unwrap().keys = vec![KeyEvent::named(
            k,
            Modifiers {
                shift,
                ..Default::default()
            },
        )];
        app.update();
    };
    key(&mut app, NamedKey::ArrowRight, false);
    assert!((h.hsv(app.world()).unwrap().h - (hue + 1.0)).abs() < 0.01);
    key(&mut app, NamedKey::ArrowLeft, true);
    assert!((h.hsv(app.world()).unwrap().h - (hue - 9.0)).abs() < 0.01);
    assert_eq!(changes(&app).last().map(|c| c.1), Some(true), "keys commit");
    key(&mut app, NamedKey::End, false);
    assert_eq!(h.hsv(app.world()).unwrap().h, 359.0);
}

fn type_hex(app: &mut App, field: Entity, text: &str) {
    request_focus(app.world_mut(), field);
    app.update();
    let select_all = KeyEvent::character(
        'a',
        Modifiers {
            super_key: cfg!(target_os = "macos"),
            ctrl: !cfg!(target_os = "macos"),
            ..Default::default()
        },
    );
    let mut keys = vec![select_all];
    keys.extend(
        text.chars()
            .map(|c| KeyEvent::character(c, Modifiers::default())),
    );
    app.world_mut().resource_mut::<Input>().unwrap().keys = keys;
    app.update();
}

#[test]
fn the_hex_field_applies_valid_codes_and_reverts_junk() {
    let (mut app, host) = setup();
    let h = picker(&mut app, host, PINK);
    type_hex(&mut app, h.hex, "#00ff00");
    assert_eq!(
        color_hex(h.color(app.world()).unwrap()),
        "#00FF00",
        "live while typing"
    );
    app.world_mut().resource_mut::<Input>().unwrap().keys =
        vec![KeyEvent::named(NamedKey::Enter, Modifiers::default())];
    app.update();
    assert_eq!(changes(&app).last(), Some(&("#00FF00".to_string(), true)));
    type_hex(&mut app, h.hex, "f80");
    app.world_mut().resource_mut::<Input>().unwrap().keys =
        vec![KeyEvent::named(NamedKey::Enter, Modifiers::default())];
    app.update();
    assert_eq!(
        color_hex(h.color(app.world()).unwrap()),
        "#FF8800",
        "short form"
    );
    type_hex(&mut app, h.hex, "zz");
    app.world_mut().resource_mut::<Input>().unwrap().keys =
        vec![KeyEvent::named(NamedKey::Enter, Modifiers::default())];
    app.update();
    assert_eq!(color_hex(h.color(app.world()).unwrap()), "#FF8800");
    assert_eq!(
        app.world().get::<Label>(h.hex).unwrap().text,
        "#FF8800",
        "reverted"
    );
}

#[test]
fn swatches_commit_and_remounts_only_adopt_a_new_value() {
    let (mut app, host) = setup();
    let h = picker(&mut app, host, PINK);
    let swatch = children_of(app.world(), h.root)
        .into_iter()
        .last()
        .map(|row| children_of(app.world(), row)[0])
        .unwrap();
    try_activate(app.world_mut(), swatch);
    app.update();
    assert_eq!(color_hex(h.color(app.world()).unwrap()), "#00FF00");
    assert_eq!(changes(&app).last(), Some(&("#00FF00".to_string(), true)));
    // The host still mounts pink: the draft is kept until the value changes.
    picker(&mut app, host, PINK);
    assert_eq!(color_hex(h.color(app.world()).unwrap()), "#00FF00");
    let blue = Color::rgb(0.0, 0.0, 1.0);
    picker(&mut app, host, blue);
    assert_eq!(color_hex(h.color(app.world()).unwrap()), "#0000FF");
    h.destroy(app.world_mut()).unwrap();
    assert!(!app.world().is_alive(h.root));
}

#[test]
fn a_well_opens_its_picker_and_reports_as_itself() {
    let (mut app, host) = setup();
    let well = ColorWell::mount(
        app.world_mut(),
        host,
        UiId(1),
        ColorPickerProps::new("Accent").swatches([GREEN]),
        PINK,
    )
    .unwrap();
    app.update();
    assert!(!well.popover.is_open(app.world()));
    assert_eq!(
        spoken(&app, well.root),
        format!("Accent, {}", color_hex(PINK))
    );
    try_activate(app.world_mut(), well.root);
    app.update();
    assert!(well.popover.is_open(app.world()));
    assert_eq!(
        app.world().resource::<Focus>().unwrap().entity,
        Some(well.picker.square)
    );
    let swatch = children_of(app.world(), well.picker.root)
        .into_iter()
        .last()
        .map(|row| children_of(app.world(), row)[0])
        .unwrap();
    try_activate(app.world_mut(), swatch);
    app.update();
    let got = events::<ColorChanged>(app.world()).last().copied().unwrap();
    assert_eq!(got.source, well.root);
    assert_eq!(color_hex(got.color), "#00FF00");
    app.update();
    assert_eq!(spoken(&app, well.root), "Accent, #00FF00");
    let popover = well.popover.root;
    well.destroy(app.world_mut()).unwrap();
    assert!(!app.world().is_alive(well.root));
    assert!(!app.world().is_alive(popover));
}
