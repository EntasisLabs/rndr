//! `SettingsSection`, `SettingsRow`, `NavigationRow` and `ShortcutRecorder`.

use rndr_kit::{view, Cx, Harness, UiConsumer, View};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Page {
    Main,
    Advanced,
}

struct Prefs {
    sync: bool,
    theme: usize,
    pages: Vec<Page>,
    keys: Option<String>,
    recorder: bool,
    advanced: bool,
    /// Extra rows, by key, in order.
    extras: Vec<u32>,
    searched: usize,
    went: Option<u32>,
    log: Vec<String>,
}

#[derive(Clone, Debug)]
enum Act {
    Sync(bool),
    Theme(usize),
    Open,
    Back,
    Bind(String),
    Unbind,
    Search,
    Extra(u32),
}

impl UiConsumer for Prefs {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            height: Fill,
            pages: Pages {
                on_back: Back,
                stack: for page in &self.pages {
                    match page {
                        Page::Main => Page {
                            key: "main",
                            title: "Settings",
                            general: SettingsSection {
                                title: "General",
                                detail: "How the app behaves.",
                                gap: 8,
                                sync: SettingsRow {
                                    title: "Sync",
                                    detail: "Keep notes the same everywhere.",
                                    control: Switch("Sync", checked = self.sync, on_change = Sync),
                                },
                                theme: SettingsRow {
                                    title: "Theme",
                                    control: Select(
                                        "Theme",
                                        options = [(0, "Light"), (1, "Dark"), (2, "System")],
                                        selected = self.theme,
                                        on_change = Theme,
                                    ),
                                },
                                extras: for n in &self.extras {
                                    SettingsRow {
                                        key: *n,
                                        title: "Extra {n}",
                                        go: Button("Go {n}", on_press = Extra(*n)),
                                    }
                                },
                                more: NavigationRow(
                                    "Advanced",
                                    value = "2 changed",
                                    enabled = self.advanced,
                                    on_press = Open,
                                ),
                            },
                            keys: SettingsSection {
                                title: "Shortcuts",
                                search: SettingsRow {
                                    title: "Search",
                                    record: ShortcutRecorder(
                                        "Search",
                                        keys = self.keys.as_deref(),
                                        enabled = self.recorder,
                                        on_change = Bind,
                                        on_clear = Unbind,
                                    ),
                                },
                            },
                            bind: if let Some(keys) = &self.keys {
                                Shortcut(keys, on_press = Search)
                            },
                        },
                        Page::Advanced => Page {
                            key: "advanced",
                            title: "Advanced",
                            note: Text("Nothing to see"),
                        },
                    }
                },
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        self.log.push(format!("{action:?}"));
        match action {
            Act::Sync(on) => self.sync = on,
            Act::Theme(i) => self.theme = i,
            Act::Open => self.pages.push(Page::Advanced),
            Act::Back => {
                self.pages.pop();
            }
            Act::Bind(keys) => self.keys = Some(keys),
            Act::Unbind => self.keys = None,
            Act::Search => self.searched += 1,
            Act::Extra(n) => self.went = Some(n),
        }
    }
}

fn prefs() -> Harness<Prefs> {
    let screen = Prefs {
        sync: false,
        theme: 2,
        pages: vec![Page::Main],
        keys: None,
        recorder: true,
        advanced: true,
        extras: vec![1, 2],
        searched: 0,
        went: None,
        log: Vec::new(),
    };
    let mut ui = Harness::build(screen, (640.0, 720.0), |_| {});
    ui.frame();
    ui
}

const MAIN: &str = "pages/stack/main";

fn at(path: &str) -> String {
    format!("{MAIN}/{path}")
}

fn name(ui: &mut Harness<Prefs>, path: &str) -> String {
    let world = ui.app().world();
    let entity = rndr_kit::entity::<Prefs>(world, path).expect(path);
    world
        .get::<rndr_core::Semantics>(entity)
        .and_then(|s| s.name.clone())
        .unwrap_or_default()
}

#[test]
fn rows_hold_their_controls_and_send_what_they_send() {
    let mut ui = prefs();
    let problems = rndr_kit::problems::<Prefs>(ui.app().world());
    assert!(problems.is_empty(), "{problems:?}");
    let tree = ui.tree();
    for line in [
        "general: SettingsSection \"General\" detail=\"How the app behaves.\" gap=8",
        "sync: SettingsRow \"Sync\" detail=\"Keep notes the same everywhere.\"",
        "more: NavigationRow \"Advanced\" value=\"2 changed\" [on_press]",
    ] {
        assert!(tree.contains(line), "{line}\n{tree}");
    }
    assert!(!tree.contains("(empty)"), "{tree}");
    // Titles and detail lines are on screen, once each.
    let world = ui.app().world();
    let section = rndr_kit::entity::<Prefs>(world, &at("general")).unwrap();
    let shown: Vec<String> = descendants(world, section)
        .into_iter()
        .filter(|e| !world.has::<rndr_core::Hidden>(*e))
        .filter_map(|e| Some(world.get::<rndr_core::Label>(e)?.text.clone()))
        .collect();
    for text in [
        "General",
        "How the app behaves.",
        "Sync",
        "Keep notes the same everywhere.",
        "Theme",
    ] {
        let count = shown.iter().filter(|t| *t == text).count();
        assert_eq!(count, 1, "{text:?} in {shown:?}");
    }

    ui.press(&at("general/sync/control")).unwrap();
    assert!(ui.screen().sync);
    ui.choose(&at("general/theme/control"), "Dark").unwrap();
    assert_eq!(ui.screen().theme, 1);
    ui.press(&at("general/extras/2/go")).unwrap();
    assert_eq!(ui.screen().went, Some(2));

    // The control sits at the row's trailing edge, beside its title.
    let world = ui.app().world();
    let rect = |path: &str| {
        let e = rndr_kit::entity::<Prefs>(world, &at(path)).unwrap();
        *world.get::<rndr_core::Rect>(e).unwrap()
    };
    let (row, control) = (rect("general/sync"), rect("general/sync/control"));
    assert!(control.x > row.x + row.w / 2.0, "{row:?} {control:?}");
    assert!((control.x + control.w - (row.x + row.w)).abs() < 1.0);
    assert!(control.y >= row.y && control.y + control.h <= row.y + row.h + 0.5);
    // Rows come one under another, in the section.
    let (section, theme) = (rect("general"), rect("general/theme"));
    assert!(theme.y > row.y + row.h - 0.5, "{row:?} {theme:?}");
    assert!(theme.y + theme.h <= section.y + section.h + 0.5);
}

#[test]
fn keyed_rows_keep_their_entities_by_key() {
    let mut ui = prefs();
    let world = ui.app().world();
    let one = rndr_kit::entity::<Prefs>(world, &at("general/extras/1")).unwrap();
    let two = rndr_kit::entity::<Prefs>(world, &at("general/extras/2")).unwrap();
    rndr_kit::update::<Prefs, _>(ui.app().world_mut(), |p| p.extras = vec![2, 3]);
    ui.frame();
    let world = ui.app().world();
    assert_eq!(
        rndr_kit::entity::<Prefs>(world, &at("general/extras/2")),
        Some(two)
    );
    assert!(rndr_kit::entity::<Prefs>(world, &at("general/extras/1")).is_none());
    let three = rndr_kit::entity::<Prefs>(world, &at("general/extras/3")).unwrap();
    assert_ne!(three, one);
    // Row 2 is above row 3: the order is the view's.
    ui.wait(600);
    let world = ui.app().world();
    let y2 = world.get::<rndr_core::Rect>(two).unwrap().y;
    let y3 = world.get::<rndr_core::Rect>(three).unwrap().y;
    assert!(y2 < y3, "{y2} {y3}");
}

#[test]
fn a_navigation_row_pushes_a_page_and_says_its_value() {
    let mut ui = prefs();
    assert_eq!(name(&mut ui, &at("general/more")), "Advanced, 2 changed");
    ui.press(&at("general/more")).unwrap();
    assert_eq!(ui.screen().pages, [Page::Main, Page::Advanced]);
    ui.settle().unwrap();
    assert!(ui.tree().contains("note: Text \"Nothing to see\""));
    ui.press("pages/back").unwrap();
    assert_eq!(ui.screen().pages, [Page::Main]);

    // Disabled, it can't be pressed and sends nothing.
    rndr_kit::update::<Prefs, _>(ui.app().world_mut(), |p| p.advanced = false);
    ui.frame();
    assert!(ui.press(&at("general/more")).is_err());
    assert_eq!(ui.screen().pages, [Page::Main]);
    let view = ui.screen().view();
    assert!(view.press(&at("general/more")).is_none());
}

#[test]
fn the_navigation_row_shows_its_value_and_chevron_inside_it() {
    let mut ui = prefs();
    let world = ui.app().world();
    let row = rndr_kit::entity::<Prefs>(world, &at("general/more")).unwrap();
    let rect = *world.get::<rndr_core::Rect>(row).unwrap();
    let labels: Vec<(String, rndr_core::Rect)> = descendants(world, row)
        .into_iter()
        .filter(|e| !world.has::<rndr_core::Hidden>(*e))
        .filter_map(|e| {
            let label = world.get::<rndr_core::Label>(e)?;
            Some((label.text.clone(), *world.get::<rndr_core::Rect>(e)?))
        })
        .collect();
    let find = |text: &str| labels.iter().find(|(t, _)| t == text).map(|(_, r)| *r);
    let value = find("2 changed").unwrap_or_else(|| panic!("{labels:?}"));
    let chevron = find(&rndr_core::Icon::ChevronRight.scalar().to_string()).unwrap();
    let title = find("Advanced").unwrap();
    assert!(value.x > title.x, "{labels:?}");
    assert!(chevron.x >= value.x + value.w, "{labels:?}");
    assert!(
        chevron.x + chevron.w <= rect.x + rect.w,
        "{labels:?} {rect:?}"
    );
    assert!(value.y >= rect.y && value.y + value.h <= rect.y + rect.h + 0.5);
    // A click on the value presses the row.
    let at = [value.x + value.w / 2.0, value.y + value.h / 2.0];
    for (pressed, down, released) in [
        (true, true, false),
        (false, false, true),
        (false, false, false),
    ] {
        let input = ui
            .app()
            .world_mut()
            .resource_mut::<rndr_core::Input>()
            .unwrap();
        input.pointer.position = at;
        input.pointer.button = rndr_core::PointerButton::Left;
        input.pointer.press_at = down.then_some(at);
        (
            input.pointer.pressed,
            input.pointer.down,
            input.pointer.released,
        ) = (pressed, down, released);
        ui.frame();
    }
    assert_eq!(ui.screen().pages, [Page::Main, Page::Advanced]);
}

fn descendants(world: &rndr_core::World, root: rndr_core::Entity) -> Vec<rndr_core::Entity> {
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(e) = stack.pop() {
        out.push(e);
        stack.extend(rndr_core::children_of(world, e));
    }
    out
}

#[test]
fn a_recorder_records_keys_and_hands_them_to_the_app() {
    let mut ui = prefs();
    let record = at("keys/search/record");
    assert_eq!(name(&mut ui, &record), "Search, not set");
    ui.press(&record).unwrap();
    ui.key("Mod+K").unwrap();
    assert_eq!(ui.screen().keys.as_deref(), Some("Mod+K"));
    assert_eq!(ui.screen().log, ["Bind(\"Mod+K\")"]);
    assert!(name(&mut ui, &record).starts_with("Search, "));
    assert_ne!(name(&mut ui, &record), "Search, not set");
    // The keys it recorded now run the shortcut the app bound to them.
    ui.key("Mod+K").unwrap();
    assert_eq!(ui.screen().searched, 1);

    // Recording the keys it already has is no change; while it records,
    // the shortcut stands down.
    ui.press(&record).unwrap();
    ui.key("Mod+K").unwrap();
    assert_eq!(ui.screen().log.len(), 2, "{:?}", ui.screen().log);
    assert_eq!(ui.screen().searched, 1);

    // A new one.
    ui.press(&record).unwrap();
    ui.key("Mod+Shift+P").unwrap();
    assert_eq!(ui.screen().keys.as_deref(), Some("Mod+Shift+P"));

    // A bare letter is not a shortcut: it keeps waiting. Escape stops.
    ui.press(&record).unwrap();
    ui.key("j").unwrap();
    ui.key("escape").unwrap();
    assert_eq!(ui.screen().keys.as_deref(), Some("Mod+Shift+P"));

    // Backspace clears.
    ui.press(&record).unwrap();
    ui.key("backspace").unwrap();
    assert_eq!(ui.screen().keys, None);
    assert_eq!(ui.screen().log.last().unwrap(), "Unbind");
    assert_eq!(name(&mut ui, &record), "Search, not set");
}

#[test]
fn a_disabled_recorder_records_nothing() {
    let mut ui = prefs();
    let record = at("keys/search/record");
    rndr_kit::update::<Prefs, _>(ui.app().world_mut(), |p| p.recorder = false);
    ui.frame();
    assert!(ui.press(&record).is_err());
    ui.key("Mod+K").unwrap();
    assert_eq!(ui.screen().keys, None);
    assert!(ui.screen().log.is_empty());
}

#[test]
fn a_recorder_disabled_while_recording_stops() {
    let mut ui = prefs();
    let record = at("keys/search/record");
    ui.press(&record).unwrap();
    rndr_kit::update::<Prefs, _>(ui.app().world_mut(), |p| p.recorder = false);
    ui.frame();
    ui.key("Mod+K").unwrap();
    assert_eq!(ui.screen().keys, None);
    assert!(ui.screen().log.is_empty());
}

#[test]
fn keys_a_recorder_cannot_show_are_a_problem() {
    let mut ui = prefs();
    rndr_kit::update::<Prefs, _>(ui.app().world_mut(), |p| {
        p.keys = Some("Mod+K Mod+S".into());
    });
    ui.frame();
    let problems = rndr_kit::problems::<Prefs>(ui.app().world());
    assert!(
        problems.iter().any(|p| p.path == at("keys/search/record")),
        "{problems:?}"
    );
}
