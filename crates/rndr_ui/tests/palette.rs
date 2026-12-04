//! Headless command palette. Not a screen-reader or native-keyboard certificate.
use rndr_core::*;
use rndr_ui::collections::{ItemId, VirtualViewHandle};
use rndr_ui::palette::*;
use rndr_ui::{UiId, UiPlugin};

fn open_palette(commands: &[PaletteCommand]) -> (Sim, Entity, PaletteHandle) {
    let mut sim = Sim::new();
    sim.app.add_plugin(UiPlugin);
    sim.world().insert_resource(Viewport::new(800.0, 600.0));
    let anchor = sim.world().spawn((
        Layout {
            width: Size::Px(560.0),
            height: Size::Px(32.0),
            ..Layout::column()
        },
        Focusable,
        Button::new("Search"),
    ));
    let mut props = PaletteProps::new("Commands");
    props.list_height = 400.0;
    props.row_height = 32.0;
    let palette = CommandPalette::mount(sim.world(), anchor, UiId(7), props).unwrap();
    palette.set_commands(sim.world(), commands).unwrap();
    assert!(palette.open(sim.world()));
    sim.update();
    (sim, anchor, palette)
}

fn commands() -> Vec<PaletteCommand> {
    let mut search = PaletteCommand::new(1, "Search memory");
    search.icon = Some(Icon::Search);
    search.shortcut = "Ctrl+K".into();
    search.group = Some("Memory".into());
    let mut resume = PaletteCommand::new(2, "Résumé builder");
    resume.group = Some("Memory".into());
    let mut settings = PaletteCommand::new(3, "Open settings");
    settings.icon = Some(Icon::Settings);
    settings.shortcut = "Ctrl+,".into();
    settings.group = Some("Session".into());
    let mut quit = PaletteCommand::new(4, "Quit");
    quit.enabled = false;
    quit.group = Some("Session".into());
    vec![search, resume, settings, quit]
}

fn press(sim: &mut Sim, key: NamedKey) {
    sim.world().resource_mut::<Input>().unwrap().keys =
        vec![KeyEvent::named(key, Modifiers::default())];
    sim.update();
}

fn type_text(sim: &mut Sim, text: &str) {
    sim.world().resource_mut::<Input>().unwrap().keys = text
        .chars()
        .map(|ch| KeyEvent::character(ch, Modifiers::default()))
        .collect();
    sim.update();
}

fn row_label(world: &World, row: Entity, text: &str) -> Option<Entity> {
    fn walk(world: &World, entity: Entity, text: &str, found: &mut Option<Entity>) {
        if found.is_some() {
            return;
        }
        if world
            .get::<Label>(entity)
            .is_some_and(|label| label.text == text)
        {
            *found = Some(entity);
            return;
        }
        for child in children_of(world, entity) {
            walk(world, child, text, found);
        }
    }
    let mut found = None;
    walk(world, row, text, &mut found);
    found
}

#[test]
fn typing_filters_highlights_and_keeps_field_focus() {
    let (mut sim, _, palette) = open_palette(&commands());
    assert_eq!(
        sim.app.world().resource::<Focus>().unwrap().entity,
        Some(palette.field)
    );
    type_text(&mut sim, "se");
    sim.update();
    let query = palette.query(sim.app.world()).unwrap();
    assert_eq!(query.filter, "se");
    assert_eq!(query.mode, None);
    let handle = VirtualViewHandle { root: palette.list };
    assert_eq!(handle.active(sim.app.world()), Some(ItemId(1)));
    assert_eq!(
        sim.app.world().resource::<Focus>().unwrap().entity,
        Some(palette.field)
    );
    let row = handle.row(sim.app.world(), ItemId(1)).unwrap();
    let title = row_label(sim.app.world(), row.content, "Search memory").unwrap();
    let spans = sim.app.world().get::<Spans>(title).unwrap();
    assert_eq!(spans.runs.len(), 1);
    // Memory stays one section: Search, then Résumé. Settings is the other
    // section. Quit does not match.
    assert_eq!(handle.len(sim.app.world()), 5);
    assert!(handle.row(sim.app.world(), ItemId(2)).is_some());
    assert!(handle.row(sim.app.world(), ItemId(3)).is_some());
    assert!(handle.row(sim.app.world(), ItemId(4)).is_none());
}

#[test]
fn arrows_page_home_end_and_enter_activate_without_moving_focus() {
    let plain: Vec<_> = (0..8)
        .map(|id| PaletteCommand::new(id, format!("Command {id}")))
        .collect();
    let mut sim = Sim::new();
    sim.app.add_plugin(UiPlugin);
    sim.world().insert_resource(Viewport::new(800.0, 600.0));
    let anchor = sim.world().spawn((
        Layout {
            width: Size::Px(560.0),
            height: Size::Px(28.0),
            ..Layout::column()
        },
        Focusable,
        Button::new("Go"),
    ));
    let mut props = PaletteProps::new("Commands");
    props.list_height = 96.0;
    props.row_height = 32.0;
    let palette = CommandPalette::mount(sim.world(), anchor, UiId(3), props).unwrap();
    palette.set_commands(sim.world(), &plain).unwrap();
    assert!(palette.open(sim.world()));
    sim.update();
    let handle = VirtualViewHandle { root: palette.list };
    assert_eq!(handle.active(sim.app.world()), Some(ItemId(0)));
    press(&mut sim, NamedKey::ArrowDown);
    assert_eq!(handle.active(sim.app.world()), Some(ItemId(1)));
    assert_eq!(handle.selected(sim.app.world()), Some(ItemId(1)));
    press(&mut sim, NamedKey::PageDown);
    assert_eq!(handle.active(sim.app.world()), Some(ItemId(4)));
    press(&mut sim, NamedKey::End);
    assert_eq!(handle.active(sim.app.world()), Some(ItemId(7)));
    press(&mut sim, NamedKey::Home);
    assert_eq!(handle.active(sim.app.world()), Some(ItemId(0)));
    assert_eq!(
        sim.app.world().resource::<Focus>().unwrap().entity,
        Some(palette.field)
    );
    press(&mut sim, NamedKey::Enter);
    let activated: Vec<_> = events::<PaletteActivated>(sim.app.world())
        .iter()
        .map(|event| event.id)
        .collect();
    assert_eq!(activated, vec![ItemId(0)]);
    assert!(palette.is_open(sim.app.world()));
}

#[test]
fn escape_returns_focus_unless_the_host_defers_it() {
    let (mut sim, anchor, palette) = open_palette(&commands());
    palette.set_defer_escape(sim.world(), true).unwrap();
    press(&mut sim, NamedKey::Escape);
    assert!(palette.is_open(sim.app.world()));
    assert_eq!(
        sim.app.world().resource::<Focus>().unwrap().entity,
        Some(palette.field)
    );
    assert!(events::<PaletteDismissed>(sim.app.world()).is_empty());
    palette.set_defer_escape(sim.world(), false).unwrap();
    press(&mut sim, NamedKey::Escape);
    assert!(!palette.is_open(sim.app.world()));
    assert_eq!(
        sim.app.world().resource::<Focus>().unwrap().entity,
        Some(anchor)
    );
    assert_eq!(
        events::<PaletteDismissed>(sim.app.world())
            .iter()
            .map(|event| event.focus)
            .collect::<Vec<_>>(),
        vec![Some(anchor)]
    );
}

#[test]
fn prefix_mode_sections_icons_and_shortcuts() {
    let (mut sim, _, palette) = open_palette(&commands());
    palette
        .set_modes(
            sim.world(),
            &[PaletteMode::new('>', "Actions", "Filter actions")],
        )
        .unwrap();
    let mut settings = commands()[2].clone();
    settings.modes = vec!['>'];
    let mut catalog = commands();
    catalog[2] = settings;
    // Settings leaves the default mode once it is tagged for `>` only.
    palette.set_commands(sim.world(), &catalog).unwrap();
    sim.update();
    let handle = VirtualViewHandle { root: palette.list };
    assert!(handle.row(sim.app.world(), ItemId(3)).is_none());
    press(&mut sim, NamedKey::ArrowDown);
    assert_eq!(handle.active(sim.app.world()), Some(ItemId(2)));
    assert!(is_section(ItemId(1 << 63)));
    let memory = handle
        .row(sim.app.world(), ItemId(1 << 63))
        .expect("memory section");
    assert!(row_label(sim.app.world(), memory.content, "Memory").is_some());
    // The heading sits on the palette's own face. A second coat of a
    // translucent overlay would show as a band.
    assert_eq!(
        sim.app.world().get::<Color>(memory.root).map(|c| c.a),
        Some(0.0)
    );
    let search = handle.row(sim.app.world(), ItemId(1)).unwrap();
    assert!(row_label(
        sim.app.world(),
        search.content,
        &Icon::Search.scalar().to_string()
    )
    .is_some());
    assert!(row_label(sim.app.world(), search.content, "Ctrl+K").is_some());
    palette.set_query(sim.world(), ">set").unwrap();
    sim.update();
    assert_eq!(palette.query(sim.app.world()).unwrap().mode, Some('>'));
    assert_eq!(palette.query(sim.app.world()).unwrap().filter, "set");
    assert_eq!(handle.active(sim.app.world()), Some(ItemId(3)));
    assert!(handle.row(sim.app.world(), ItemId(1)).is_none());
}

#[test]
fn empty_and_async_epochs() {
    let (mut sim, _, palette) = open_palette(&commands());
    type_text(&mut sim, "zzz");
    sim.update();
    assert_eq!(
        VirtualViewHandle { root: palette.list }.len(sim.app.world()),
        0
    );
    assert_eq!(
        sim.app.world().get::<Label>(palette.status).unwrap().text,
        "No matches"
    );
    palette.set_async(sim.world(), true).unwrap();
    assert!(palette.is_loading(sim.app.world()));
    let epoch = palette.epoch(sim.app.world()).unwrap();
    assert!(!palette
        .resolve(sim.world(), epoch.wrapping_sub(1), &commands())
        .unwrap());
    assert!(palette.is_loading(sim.app.world()));
    assert!(palette.resolve(sim.world(), epoch, &commands()).unwrap());
    assert!(!palette.is_loading(sim.app.world()));
    assert!(VirtualViewHandle { root: palette.list }.len(sim.app.world()) >= 4);
    let current = palette.set_query(sim.world(), "mem").unwrap();
    assert!(palette.is_loading(sim.app.world()));
    assert!(!palette
        .resolve(sim.world(), epoch, &commands()[..1])
        .unwrap());
    assert!(VirtualViewHandle { root: palette.list }.len(sim.app.world()) >= 4);
    let narrowed = vec![commands()[0].clone()];
    assert!(palette
        .resolve(sim.world(), current.epoch, &narrowed)
        .unwrap());
    assert_eq!(
        VirtualViewHandle { root: palette.list }.active(sim.app.world()),
        Some(ItemId(1))
    );
    assert!(!palette.is_loading(sim.app.world()));
}

#[test]
fn combobox_listbox_and_active_descendant() {
    let (sim, _, palette) = open_palette(&commands());
    let world = sim.app.world();
    let field = node(world, palette.field);
    assert_eq!(field.role, AccessRole::ComboBox);
    assert_eq!(field.expanded, Some(true));
    assert_eq!(field.name, "Commands");
    let details = access_details(world, palette.field);
    assert_eq!(details.controls, Some(access_id(palette.list)));
    let row = VirtualViewHandle { root: palette.list }
        .row(world, ItemId(1))
        .unwrap()
        .root;
    assert_eq!(details.active_descendant, Some(access_id(row)));
    assert_eq!(node(world, palette.list).role, AccessRole::ListBox);
    assert_eq!(node(world, row).role, AccessRole::Option);
    assert!(world.has::<LiveRegion>(palette.status));
    assert!(world
        .get::<AccessMark>(palette.status)
        .is_some_and(|mark| mark.0 == AccessRole::Status));
}

#[test]
fn host_matcher_replaces_fuzzy() {
    fn prefix(query: &str, title: &str) -> Option<PaletteMatch> {
        if query.is_empty() || title.starts_with(query) {
            Some(PaletteMatch {
                score: 0,
                ranges: if query.is_empty() {
                    Vec::new()
                } else {
                    vec![(0, query.len())]
                },
            })
        } else {
            None
        }
    }
    let (mut sim, _, palette) = open_palette(&commands());
    palette.set_matcher(sim.world(), prefix).unwrap();
    palette.set_query(sim.world(), "Open").unwrap();
    sim.update();
    let handle = VirtualViewHandle { root: palette.list };
    assert_eq!(handle.active(sim.app.world()), Some(ItemId(3)));
    assert!(handle.row(sim.app.world(), ItemId(1)).is_none());
}

#[test]
fn ime_enter_does_not_activate() {
    let (mut sim, _, palette) = open_palette(&commands());
    let active = palette.active(sim.app.world());
    {
        let input = sim.world().resource_mut::<Input>().unwrap();
        input.ime_enabled = true;
        input.ime_preedit = "に".into();
        input.keys = vec![KeyEvent::named(NamedKey::Enter, Modifiers::default())];
    }
    sim.update();
    assert_eq!(palette.active(sim.app.world()), active);
    assert!(events::<PaletteActivated>(sim.app.world()).is_empty());
    assert_eq!(
        sim.app.world().resource::<Focus>().unwrap().entity,
        Some(palette.field)
    );
}

fn node(world: &World, entity: Entity) -> AccessNode {
    let id = access_id(entity);
    access_tree(world)
        .nodes
        .into_iter()
        .find(|candidate| candidate.id == id)
        .expect("access node")
}

#[test]
fn identity_is_the_popup() {
    let (sim, _, palette) = open_palette(&commands());
    assert_eq!(
        rndr_ui::identity(sim.app.world(), palette.root),
        Some(UiId(7))
    );
    assert_eq!(rndr_ui::identity(sim.app.world(), palette.field), None);
}

#[test]
fn icons_fit_their_slot_and_resting_rows_sit_on_the_overlay() {
    let (mut sim, _, palette) = open_palette(&commands());
    sim.world().insert_resource(rndr_ui::UiTheme {
        appearance: rndr_ui::Appearance::Dark,
        ..Default::default()
    });
    sim.update();
    sim.update();
    let world = sim.app.world();
    let theme = world.resource::<rndr_ui::UiTheme>().unwrap().clone();
    let icon = row_label(world, palette.list, &Icon::Search.scalar().to_string())
        .expect("icon glyph label");
    assert_eq!(world.get::<LabelBox>(icon).unwrap().inset_x, 0.0);
    // The list's per-frame label pass must not cut a glyph to `…`.
    assert_eq!(
        world.get::<Label>(icon).unwrap().overflow,
        TextOverflow::Visible
    );
    // Nothing inside the list paints the content plane at rest; rows show the
    // popup's overlay, and only the active row differs.
    let content = theme.color(rndr_ui::Token::Content);
    let mut stack = vec![palette.list];
    while let Some(entity) = stack.pop() {
        assert_ne!(
            world.get::<Color>(entity).copied(),
            Some(content),
            "{entity:?}"
        );
        stack.extend(children_of(world, entity));
    }
}

fn mount_with(props: PaletteProps, commands: &[PaletteCommand]) -> (Sim, Entity, PaletteHandle) {
    let mut sim = Sim::new();
    sim.app.add_plugin(UiPlugin);
    sim.world().insert_resource(Viewport::new(800.0, 600.0));
    let anchor = sim.world().spawn((
        Layout {
            width: Size::Px(200.0),
            height: Size::Px(32.0),
            ..Layout::column()
        },
        Focusable,
        Button::new("Search"),
    ));
    let palette = CommandPalette::mount(sim.world(), anchor, UiId(11), props).unwrap();
    palette.set_commands(sim.world(), commands).unwrap();
    assert!(palette.open(sim.world()));
    sim.update();
    sim.update();
    (sim, anchor, palette)
}

fn visible(world: &World, entity: Entity) -> bool {
    !world.has::<Hidden>(entity)
}

fn rich_commands() -> Vec<PaletteCommand> {
    let mut agent = PaletteCommand::new(1, "Research agent");
    agent.subtitle = "Idle since 10:42".into();
    agent.badge = "Needs attention".into();
    agent.badge_tone = rndr_ui::BadgeTone::Warning;
    agent.verb = "Open".into();
    agent.image = Some(7);
    agent.shortcut = "1".into();
    let mut run = PaletteCommand::new(2, "Run nightly sync");
    run.icon = Some(Icon::Play);
    run.verb = "Run".into();
    run.shortcut = "2".into();
    vec![agent, run]
}

#[test]
fn rich_rows_show_subtitle_badge_image_and_the_active_verb() {
    let mut props = PaletteProps::new("Spotlight");
    props.subtitle_row_height = Some(48.0);
    let (mut sim, _, palette) = mount_with(props, &rich_commands());
    let handle = VirtualViewHandle { root: palette.list };
    let world = sim.app.world();
    let agent = handle.row(world, ItemId(1)).unwrap();
    let run = handle.row(world, ItemId(2)).unwrap();
    // A row with a subtitle is two lines tall; one without keeps the base height.
    assert_eq!(world.get::<Rect>(agent.root).unwrap().h, 48.0);
    assert_eq!(world.get::<Rect>(run.root).unwrap().h, 32.0);
    let subtitle = row_label(world, agent.content, "Idle since 10:42").unwrap();
    assert!(visible(world, subtitle));
    // Rows that fit leave the list unscrollable, with no scroll track.
    let list = world.get::<Rect>(palette.list).unwrap().h;
    assert!(world.get::<Scroll>(palette.list).unwrap().content[1] <= list);
    // Title and subtitle stack inside the two-line row.
    let title = row_label(world, agent.content, "Research agent").unwrap();
    let (top, bottom) = (
        world.get::<Rect>(title).unwrap().y,
        world.get::<Rect>(subtitle).map(|r| r.y + r.h).unwrap(),
    );
    let row = world.get::<Rect>(agent.root).unwrap();
    assert!(
        top >= row.y && bottom <= row.y + row.h,
        "{top} {bottom} {row:?}"
    );
    assert!(row_label(world, agent.content, "Needs attention").is_some());
    let mut stack = vec![agent.content];
    let mut image = None;
    while let Some(e) = stack.pop() {
        if let Some(view) = world.get::<ImageView>(e) {
            image = Some((view.image, visible(world, e)));
        }
        stack.extend(children_of(world, e));
    }
    assert_eq!(image, Some((7, true)));
    // The active row trades its shortcut for the verb.
    let verb = row_label(world, agent.content, "↵ Open").unwrap();
    assert!(visible(world, verb));
    assert!(row_label(world, agent.content, "1").is_none_or(|e| !visible(world, e)));
    assert!(visible(world, row_label(world, run.content, "2").unwrap()));
    assert_eq!(
        world.get::<Semantics>(agent.root).unwrap().description,
        "Idle since 10:42, Needs attention, 1"
    );
    press(&mut sim, NamedKey::ArrowDown);
    let world = sim.app.world();
    let agent = handle.row(world, ItemId(1)).unwrap();
    let run = handle.row(world, ItemId(2)).unwrap();
    assert!(visible(
        world,
        row_label(world, run.content, "↵ Run").unwrap()
    ));
    assert!(row_label(world, agent.content, "↵ Open").is_none_or(|e| !visible(world, e)));
    assert!(visible(
        world,
        row_label(world, agent.content, "1").unwrap()
    ));
}

#[test]
fn subtitles_stay_hidden_without_a_two_line_height() {
    let (sim, _, palette) = mount_with(PaletteProps::new("Spotlight"), &rich_commands());
    let world = sim.app.world();
    let handle = VirtualViewHandle { root: palette.list };
    let agent = handle.row(world, ItemId(1)).unwrap();
    assert_eq!(world.get::<Rect>(agent.root).unwrap().h, 32.0);
    assert!(row_label(world, agent.content, "Idle since 10:42").is_none_or(|e| !visible(world, e)));
    assert_eq!(
        world.get::<Semantics>(agent.root).unwrap().description,
        "Needs attention, 1"
    );
}

#[test]
fn centered_palette_opens_near_the_top_over_a_scrim() {
    let mut props = PaletteProps::new("Spotlight");
    props.placement = PalettePlacement::Centered;
    props.width = 600.0;
    let (sim, _, palette) = mount_with(props, &commands());
    let world = sim.app.world();
    let rect = *world.get::<Rect>(palette.root).unwrap();
    assert_eq!((rect.x, rect.y, rect.w), (100.0, 56.0, 600.0));
    let shadows = world.get::<Shadows>(palette.root).unwrap();
    assert_eq!(shadows.0[0].spread, 4096.0);
    assert!(shadows.0[0].color.a > 0.0);
}

#[test]
fn header_and_detail_are_host_containers() {
    let mut props = PaletteProps::new("Spotlight");
    props.detail_width = Some(200.0);
    let (mut sim, _, palette) = mount_with(props, &commands());
    let world = sim.app.world();
    assert!(!visible(world, palette.header));
    assert!(visible(world, palette.detail));
    assert!(!visible(world, palette.body));
    assert_eq!(world.get::<Rect>(palette.detail).unwrap().w, 200.0);
    // 560 wide, 8-point padding each side, 8-point gap before the detail.
    assert_eq!(
        world.get::<Rect>(palette.list).unwrap().w,
        560.0 - 16.0 - 8.0 - 200.0
    );
    let field_bottom = {
        let r = world.get::<Rect>(palette.field).unwrap();
        r.y + r.h
    };
    let tab = sim.world().spawn((
        Layout {
            width: Size::Px(80.0),
            height: Size::Px(24.0),
            ..Layout::row()
        },
        Label::new("Home"),
    ));
    set_parent(sim.world(), tab, palette.header);
    sim.update();
    sim.update();
    let world = sim.app.world();
    assert!(visible(world, palette.header));
    let header = *world.get::<Rect>(palette.header).unwrap();
    assert!(header.y >= field_bottom);
    assert!(world.get::<Rect>(palette.list).unwrap().y >= header.y + header.h);
}

#[test]
fn custom_body_replaces_results_and_keeps_the_field() {
    let (mut sim, _, palette) = mount_with(PaletteProps::new("Spotlight"), &commands());
    let handle = VirtualViewHandle { root: palette.list };
    assert_eq!(handle.active(sim.app.world()), Some(ItemId(1)));
    palette.set_body(sim.world(), PaletteBody::Custom).unwrap();
    sim.update();
    let world = sim.app.world();
    assert_eq!(palette.body_shown(world), Some(PaletteBody::Custom));
    assert!(visible(world, palette.body));
    assert!(!visible(world, palette.list));
    assert!(!visible(world, palette.status));
    let combo = world.get::<SelectionAccess>(palette.field).unwrap();
    assert_eq!(combo.controls, Some(palette.body));
    assert_eq!(combo.active_descendant, None);
    // Arrows and Enter no longer drive the hidden list; typing still queries.
    press(&mut sim, NamedKey::ArrowDown);
    press(&mut sim, NamedKey::Enter);
    assert_eq!(handle.active(sim.app.world()), Some(ItemId(1)));
    assert!(events::<PaletteActivated>(sim.app.world()).is_empty());
    type_text(&mut sim, "se");
    assert_eq!(palette.query(sim.app.world()).unwrap().filter, "se");
    assert_eq!(
        sim.app.world().resource::<Focus>().unwrap().entity,
        Some(palette.field)
    );
    palette.set_body(sim.world(), PaletteBody::Results).unwrap();
    sim.update();
    let world = sim.app.world();
    assert!(visible(world, palette.list));
    assert!(!visible(world, palette.body));
    assert_eq!(
        world
            .get::<SelectionAccess>(palette.field)
            .unwrap()
            .controls,
        Some(palette.list)
    );
}

struct Heard(Vec<NamedKey>);

fn host_keys(world: &mut World, _palette: Entity, key: &KeyEvent) -> bool {
    let LogicalKey::Named(named) = key.logical else {
        return false;
    };
    if key.released {
        return false;
    }
    if let Some(heard) = world.resource_mut::<Heard>() {
        heard.0.push(named);
    }
    matches!(named, NamedKey::Tab | NamedKey::ArrowRight)
}

#[test]
fn host_keys_come_first_and_decline_back_to_the_palette() {
    let (mut sim, anchor, palette) = mount_with(PaletteProps::new("Spotlight"), &commands());
    sim.world().insert_resource(Heard(Vec::new()));
    palette.set_keys(sim.world(), Some(host_keys)).unwrap();
    let handle = VirtualViewHandle { root: palette.list };
    // Tab would dismiss the popup; the host takes it first.
    press(&mut sim, NamedKey::Tab);
    assert!(palette.is_open(sim.app.world()));
    // Declined keys reach the palette once.
    press(&mut sim, NamedKey::ArrowDown);
    assert_eq!(handle.active(sim.app.world()), Some(ItemId(2)));
    assert_eq!(
        sim.app.world().resource::<Heard>().unwrap().0,
        vec![NamedKey::Tab, NamedKey::ArrowDown]
    );
    // Escape declined still closes it.
    press(&mut sim, NamedKey::Escape);
    assert!(!palette.is_open(sim.app.world()));
    assert_eq!(
        sim.app.world().resource::<Focus>().unwrap().entity,
        Some(anchor)
    );
    // Without the hook Tab dismisses as before.
    palette.set_keys(sim.world(), None).unwrap();
    assert!(palette.open(sim.world()));
    sim.update();
    press(&mut sim, NamedKey::Tab);
    assert!(!palette.is_open(sim.app.world()));
}

#[test]
fn icon_glyphs_sit_whole_inside_their_well() {
    for rich in [None, Some(48.0)] {
        let mut props = PaletteProps::new("Spotlight");
        props.subtitle_row_height = rich;
        let (sim, _, palette) = mount_with(props, &rich_commands());
        let world = sim.app.world();
        let run = VirtualViewHandle { root: palette.list }
            .row(world, ItemId(2))
            .unwrap();
        let icon = row_label(world, run.content, &Icon::Play.scalar().to_string()).unwrap();
        let glyph = *world.get::<Rect>(icon).unwrap();
        let well = world.get::<Parent>(icon).unwrap().entity;
        let well = *world.get::<Rect>(well).unwrap();
        // The glyph box is its whole line, and the well holds all of it.
        assert!(glyph.h >= 14.0, "{rich:?} {glyph:?}");
        assert!(
            glyph.x >= well.x
                && glyph.y >= well.y
                && glyph.x + glyph.w <= well.x + well.w + 0.01
                && glyph.y + glyph.h <= well.y + well.h + 0.01,
            "{rich:?} {glyph:?} in {well:?}"
        );
    }
}

#[test]
fn a_new_query_starts_from_its_best_match() {
    let (mut sim, _, palette) = open_palette(&commands());
    press(&mut sim, NamedKey::End);
    assert_eq!(palette.active(sim.world()), Some(ItemId(3)));
    // "Open settings" still matches, but "Search memory" now leads.
    type_text(&mut sim, "s");
    assert_eq!(palette.active(sim.world()), Some(ItemId(1)));
    press(&mut sim, NamedKey::End);
    assert_eq!(palette.active(sim.world()), Some(ItemId(3)));
    palette.activate_first(sim.world());
    assert_eq!(palette.active(sim.world()), Some(ItemId(1)));
}

#[test]
fn an_indented_row_moves_in_with_its_icon_and_title() {
    let mut rows = rich_commands();
    let mut inner = rows[1].clone();
    inner.id = ItemId(3);
    inner.indent = 2;
    rows.push(inner);
    let mut props = PaletteProps::new("Spotlight");
    props.subtitle_row_height = Some(48.0);
    let (sim, _, palette) = mount_with(props, &rows);
    let world = sim.app.world();
    let x = |id: u64, text: &str| {
        let row = VirtualViewHandle { root: palette.list }
            .row(world, ItemId(id))
            .unwrap();
        let label = row_label(world, row.content, text).unwrap();
        world.get::<Rect>(label).unwrap().x
    };
    let icon = Icon::Play.scalar().to_string();
    for text in [icon.as_str(), "Run nightly sync"] {
        assert!((x(3, text) - x(2, text) - 32.0).abs() < 0.01, "{text:?}");
    }
}
