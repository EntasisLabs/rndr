//! `RadioGroup` and `Accordion`.
use rndr_core::*;
use rndr_ui::selection::{OptionId, SelectOption, SelectionChange, SelectionProps, SelectionValue};
use rndr_ui::*;

fn setup() -> (App, Entity) {
    let mut app = App::new();
    app.add_plugin(UiPlugin);
    app.world_mut().insert_resource(InteractionMotion::snap());
    app.world_mut().insert_resource(Viewport::new(400., 600.));
    let host = app.world_mut().spawn((Layout {
        width: Size::Fill,
        height: Size::Fill,
        ..Layout::column()
    },));
    (app, host)
}

fn options() -> Vec<SelectOption> {
    vec![
        SelectOption::new(1, "Light"),
        SelectOption {
            enabled: false,
            ..SelectOption::new(2, "Sepia")
        },
        SelectOption::new(3, "Dark"),
    ]
}

fn radio(app: &mut App, host: Entity, props: SelectionProps, selected: u64) -> RadioHandle {
    RadioGroup::mount(
        app.world_mut(),
        host,
        UiId(1),
        props,
        &options(),
        Some(OptionId(selected)),
    )
    .unwrap()
}

fn changes(app: &App) -> Vec<SelectionValue> {
    events::<SelectionChange>(app.world())
        .iter()
        .map(|c| c.value.clone())
        .collect()
}

fn key(app: &mut App, k: NamedKey) {
    app.world_mut().resource_mut::<Input>().unwrap().keys =
        vec![KeyEvent::named(k, Modifiers::default())];
    app.update();
}

#[test]
fn radio_rows_announce_state_and_the_group_is_one_tab_stop() {
    let (mut app, host) = setup();
    let r = radio(&mut app, host, SelectionProps::new("Theme"), 3);
    app.update();
    let w = app.world();
    assert_eq!(
        w.get::<SelectionAccess>(r.root).map(|a| a.role),
        Some(AccessRole::RadioGroup)
    );
    let row = |id| r.option(w, OptionId(id)).unwrap().unwrap();
    for (id, checked, stop) in [(1, false, false), (2, false, false), (3, true, true)] {
        let a = w.get::<SelectionAccess>(row(id)).unwrap();
        assert_eq!(
            (a.role, a.checked),
            (AccessRole::RadioButton, Some(checked))
        );
        assert_eq!(w.get::<TabStop>(row(id)).map(|t| t.0), Some(stop));
    }
    assert!(!access_details(w, row(2)).activate, "disabled option");
    assert_eq!(
        w.get::<Semantics>(row(1))
            .and_then(|s| s.name.clone())
            .as_deref(),
        Some("Light")
    );
}

#[test]
fn activation_and_arrows_request_values_that_the_host_accepts() {
    let (mut app, host) = setup();
    let r = radio(&mut app, host, SelectionProps::new("Theme"), 1);
    app.update();
    let light = r.option(app.world(), OptionId(1)).unwrap().unwrap();
    let dark = r.option(app.world(), OptionId(3)).unwrap().unwrap();
    assert_eq!(
        try_activate(app.world_mut(), dark),
        ActivationResult::Accepted
    );
    app.update();
    assert_eq!(
        changes(&app),
        vec![SelectionValue::Selected(vec![OptionId(3)])]
    );
    // Selection waits for the host.
    assert_eq!(r.selected(app.world()).unwrap(), Some(OptionId(1)));
    radio(&mut app, host, SelectionProps::new("Theme"), 3);
    assert_eq!(r.selected(app.world()).unwrap(), Some(OptionId(3)));

    // Arrows skip the disabled option and wrap, requesting as they go.
    request_focus(app.world_mut(), dark);
    app.update();
    key(&mut app, NamedKey::ArrowDown);
    assert_eq!(
        app.world().resource::<Focus>().and_then(|f| f.entity),
        Some(light),
        "wrapped past the end"
    );
    assert_eq!(
        changes(&app).last(),
        Some(&SelectionValue::Selected(vec![OptionId(1)]))
    );
    key(&mut app, NamedKey::ArrowDown);
    assert_eq!(
        app.world().resource::<Focus>().and_then(|f| f.entity),
        Some(dark),
        "skipped the disabled option"
    );
}

#[test]
fn readonly_groups_refuse_changes_and_bad_props_are_rejected() {
    let (mut app, host) = setup();
    let props = SelectionProps {
        readonly: true,
        ..SelectionProps::new("Theme")
    };
    let r = radio(&mut app, host, props, 1);
    app.update();
    let dark = r.option(app.world(), OptionId(3)).unwrap().unwrap();
    try_activate(app.world_mut(), dark);
    app.update();
    assert!(changes(&app).is_empty());
    let dup = [SelectOption::new(1, "A"), SelectOption::new(1, "B")];
    assert_eq!(
        RadioGroup::mount(
            app.world_mut(),
            host,
            UiId(2),
            SelectionProps::new("x"),
            &dup,
            None
        )
        .err(),
        Some(UiError::InvalidProps)
    );
    // A stale selection shows as none.
    let r = RadioGroup::mount(
        app.world_mut(),
        host,
        UiId(3),
        SelectionProps::new("y"),
        &options(),
        Some(OptionId(99)),
    )
    .unwrap();
    assert_eq!(r.selected(app.world()).unwrap(), None);
}

fn sections() -> Vec<AccordionSection> {
    vec![
        AccordionSection::new(UiId(1), "One"),
        AccordionSection::new(UiId(2), "Two"),
        AccordionSection::new(UiId(3), "Three"),
    ]
}

fn toggled(app: &App) -> Vec<(UiId, bool)> {
    events::<AccordionToggled>(app.world())
        .iter()
        .map(|e| (e.section, e.open))
        .collect()
}

#[test]
fn headers_toggle_sections_and_single_mode_keeps_one_open() {
    let (mut app, host) = setup();
    let a = Accordion::mount(
        app.world_mut(),
        host,
        UiId(1),
        &sections(),
        &[UiId(1)],
        true,
    )
    .unwrap();
    app.update();
    let w = app.world();
    let disclosure = w
        .get::<SelectionAccess>(a.header(w, UiId(1)).unwrap())
        .unwrap();
    assert_eq!(disclosure.role, AccessRole::Disclosure);
    assert_eq!(disclosure.expanded, Some(true));
    assert_eq!(disclosure.controls, a.content(w, UiId(1)).ok());

    let two = a.header(app.world(), UiId(2)).unwrap();
    try_activate(app.world_mut(), two);
    app.update();
    assert_eq!(toggled(&app), vec![(UiId(2), true)]);
    assert!(a.is_open(app.world(), UiId(2)).unwrap());
    assert!(!a.is_open(app.world(), UiId(1)).unwrap(), "single mode");

    // Programmatic changes are silent.
    a.set_open(app.world_mut(), UiId(3), true).unwrap();
    app.update();
    assert!(toggled(&app).is_empty());
    assert!(!a.is_open(app.world(), UiId(2)).unwrap());
}

#[test]
fn closed_bodies_keep_their_content_but_leave_focus_and_assistive_tech() {
    let (mut app, host) = setup();
    let a = Accordion::mount(
        app.world_mut(),
        host,
        UiId(1),
        &sections(),
        &[UiId(1)],
        false,
    )
    .unwrap();
    let body = a.content(app.world(), UiId(1)).unwrap();
    let button = controls::Button::mount(
        app.world_mut(),
        body,
        UiId(9),
        controls::ButtonProps::new("Inside", controls::HostIntent::Command(9)),
    )
    .unwrap();
    app.update();
    assert!(access_details(app.world(), button.root).focus);

    a.set_open(app.world_mut(), UiId(1), false).unwrap();
    app.update();
    app.update();
    assert!(app.world().has::<Hidden>(body));
    assert!(!access_details(app.world(), button.root).focus);
    assert!(app.world().is_alive(button.root), "content stays mounted");

    a.set_open(app.world_mut(), UiId(1), true).unwrap();
    app.update();
    assert!(!app.world().has::<Hidden>(body));
    assert!(access_details(app.world(), button.root).focus);

    // A new structure rebuilds sections and detaches, not destroys, content.
    let mut fewer = sections();
    fewer.remove(0);
    Accordion::mount(app.world_mut(), host, UiId(1), &fewer, &[], false).unwrap();
    assert!(app.world().is_alive(button.root));
    assert!(app.world().get::<Parent>(button.root).is_none());
    assert_eq!(
        Accordion::mount(app.world_mut(), host, UiId(2), &[], &[], false).err(),
        Some(UiError::InvalidProps)
    );
}
