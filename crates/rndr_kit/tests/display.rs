//! `Badge`, `Keybind` and `HoverCard`: what they show, and when the card is
//! there.

use rndr_core::{children_of, Color, Entity, Hidden, Label, Platform, Semantics, World};
use rndr_kit::{view, BadgeTone, Cx, Harness, UiConsumer, View};
use rndr_ui::UiError;

struct Shown {
    count: usize,
    tone: BadgeTone,
    keys: &'static str,
    role: &'static str,
    title: &'static str,
    card: bool,
    button: bool,
    pressed: usize,
}

impl Default for Shown {
    fn default() -> Self {
        Self {
            count: 3,
            tone: BadgeTone::Accent,
            keys: "Mod+Shift+P",
            role: "Analyst",
            title: "Ada Lovelace",
            card: true,
            button: false,
            pressed: 0,
        }
    }
}

#[derive(Clone)]
enum Act {
    Press,
}

impl UiConsumer for Shown {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            gap: 8,
            unread: Badge("{self.count} new", tone = self.tone),
            keys: Keybind(self.keys),
            first: Button("First", on_press = Press),
            person: if self.card {
                if self.button {
                    HoverCard {
                        label: self.title,
                        who: Button("Ada", on_press = Press),
                        card: Column {
                            name: Text("Ada Lovelace", role = Title),
                            role: Text(self.role),
                        },
                    }
                } else {
                    HoverCard {
                        label: self.title,
                        width: 240,
                        who: Avatar("Ada Lovelace"),
                        card: Column {
                            name: Text("Ada Lovelace", role = Title),
                            role: Text(self.role),
                        },
                    }
                }
            },
            last: Button("Last", on_press = Press),
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Press => self.pressed += 1,
        }
    }
}

fn on(platform: Platform, screen: Shown) -> Harness<Shown> {
    Harness::build(screen, (800.0, 600.0), |world| {
        world.insert_resource(platform)
    })
}

fn at(ui: &mut Harness<Shown>, path: &str) -> Entity {
    rndr_kit::entity::<Shown>(ui.app().world(), path).unwrap_or_else(|| panic!("no `{path}`"))
}

fn name(world: &World, entity: Entity) -> String {
    world
        .get::<Semantics>(entity)
        .and_then(|s| s.name.clone())
        .unwrap_or_default()
}

/// The text of each chip of a keybind.
fn chips(world: &World, keybind: Entity) -> Vec<String> {
    children_of(world, keybind)
        .into_iter()
        .filter_map(|chip| {
            let label = *children_of(world, chip).first()?;
            Some(world.get::<Label>(label)?.text.clone())
        })
        .collect()
}

/// Whether the card is showing, by what it holds.
fn card_open(ui: &mut Harness<Shown>) -> bool {
    let content = at(ui, "person/card");
    rndr_core::ancestor_with::<Hidden>(ui.app().world(), content).is_none()
}

fn change(ui: &mut Harness<Shown>, edit: impl FnOnce(&mut Shown)) {
    let world = ui.app().world_mut();
    rndr_kit::update::<Shown, ()>(world, edit);
    ui.frame();
}

fn problems(ui: &mut Harness<Shown>) -> Vec<rndr_kit::Problem> {
    rndr_kit::problems::<Shown>(ui.app().world())
}

#[test]
fn a_badge_shows_its_text_in_its_tone_and_keeps_its_entity() {
    let mut ui = on(Platform::X11, Shown::default());
    let badge = at(&mut ui, "unread");
    assert_eq!(name(ui.app().world(), badge), "3 new");
    let accent = *ui.app().world().get::<Color>(badge).expect("a tint");

    change(&mut ui, |s| {
        s.count = 4;
        s.tone = BadgeTone::Danger;
    });
    assert_eq!(at(&mut ui, "unread"), badge, "the same badge");
    assert_eq!(name(ui.app().world(), badge), "4 new");
    let danger = *ui.app().world().get::<Color>(badge).unwrap();
    assert_ne!(accent, danger, "the tone reaches the badge");
    assert!(ui.tree().contains("unread: Badge \"4 new\" tone=Danger"));
}

#[test]
fn a_keybind_shows_keys_as_menus_do_on_each_platform() {
    let mut ui = on(Platform::X11, Shown::default());
    let keys = at(&mut ui, "keys");
    let world = ui.app().world();
    assert_eq!(chips(world, keys), ["Ctrl", "Shift", "P"]);
    assert_eq!(name(world, keys), "Ctrl Shift P");

    let mut ui = on(Platform::Mac, Shown::default());
    let keys = at(&mut ui, "keys");
    let world = ui.app().world();
    assert_eq!(chips(world, keys), ["\u{21E7}", "\u{2318}", "P"]);
    assert_eq!(name(world, keys), "Shift Command P");

    // A chord, a symbol, and keys alone, which only show.
    let mut ui = on(Platform::Windows, Shown::default());
    for (written, shown) in [
        ("Mod+K Mod+S", &["Ctrl", "K", "Ctrl", "S"][..]),
        ("Mod+Shift+=", &["Ctrl", "Shift", "="]),
        ("Escape", &["Escape"]),
        ("Alt+F4", &["Alt", "F4"]),
    ] {
        change(&mut ui, |s| s.keys = written);
        let keys = at(&mut ui, "keys");
        assert_eq!(chips(ui.app().world(), keys), shown, "{written}");
    }
    assert!(problems(&mut ui).is_empty());
}

#[test]
fn keys_that_cannot_be_read_are_a_problem_and_the_chips_stay() {
    let mut ui = on(Platform::X11, Shown::default());
    let keys = at(&mut ui, "keys");
    change(&mut ui, |s| s.keys = "Mod+");
    assert_eq!(
        problems(&mut ui),
        [rndr_kit::Problem {
            path: "keys".into(),
            error: UiError::InvalidProps
        }]
    );
    assert_eq!(chips(ui.app().world(), keys), ["Ctrl", "Shift", "P"]);
}

#[test]
fn a_hover_card_opens_on_a_resting_pointer_and_goes_when_it_leaves() {
    let mut ui = on(Platform::X11, Shown::default());
    assert!(!card_open(&mut ui), "closed at first");
    ui.run("point person/who").unwrap();
    assert!(!card_open(&mut ui), "not on a pass");
    ui.wait(300);
    assert!(card_open(&mut ui), "open after a rest");
    let content = at(&mut ui, "person/card");
    let card =
        rndr_core::ancestor_with::<rndr_core::AnchoredPopup>(ui.app().world(), content).unwrap();
    assert_eq!(name(ui.app().world(), card), "Ada Lovelace");
    let width = ui.app().world().get::<rndr_core::Rect>(card).unwrap().w;
    assert_eq!(width, 240.0, "its width");

    ui.run("point away\nwait 250").unwrap();
    assert!(!card_open(&mut ui), "closed once the pointer left");
}

#[test]
fn a_hover_card_opens_on_focus_and_goes_with_it() {
    let mut ui = on(Platform::X11, Shown::default());
    ui.run("press first\nkey tab").unwrap();
    assert_eq!(
        ui.focused().as_deref(),
        Some("person"),
        "the avatar's wrapper"
    );
    ui.frame();
    assert!(card_open(&mut ui), "open at once on focus");
    ui.run("key tab\nwait 250").unwrap();
    assert_eq!(ui.focused().as_deref(), Some("last"));
    assert!(!card_open(&mut ui), "closed with focus gone");

    // Escape puts it away while focus stays.
    ui.run("key shift+tab").unwrap();
    ui.frame();
    assert!(card_open(&mut ui));
    ui.run("key escape").unwrap();
    assert!(!card_open(&mut ui), "escape");
    assert_eq!(ui.focused().as_deref(), Some("person"));
}

#[test]
fn a_target_that_takes_focus_keeps_it_and_its_presses() {
    let screen = Shown {
        button: true,
        ..Shown::default()
    };
    let mut ui = on(Platform::X11, screen);
    ui.run("press person").unwrap();
    assert_eq!(ui.screen().pressed, 1, "the path names the button");
    ui.run("press first\nkey tab").unwrap();
    assert_eq!(ui.focused().as_deref(), Some("person"));
    ui.frame();
    assert!(card_open(&mut ui), "the button's focus opens it");
    // One stop for the target: the next tab leaves it.
    ui.run("key tab").unwrap();
    assert_eq!(ui.focused().as_deref(), Some("last"));
}

#[test]
fn the_card_changes_in_place_and_leaves_with_its_node() {
    let mut ui = on(Platform::X11, Shown::default());
    ui.run("point person/who\nwait 300").unwrap();
    let role = at(&mut ui, "person/card/role");
    change(&mut ui, |s| s.role = "Engineer");
    assert_eq!(at(&mut ui, "person/card/role"), role, "the same text");
    let text = ui.app().world().get::<Label>(role).unwrap().text.clone();
    assert_eq!(text, "Engineer");
    assert!(card_open(&mut ui), "still open");
    change(&mut ui, |s| s.title = "Countess of Lovelace");
    let card =
        rndr_core::ancestor_with::<rndr_core::AnchoredPopup>(ui.app().world(), role).unwrap();
    assert_eq!(name(ui.app().world(), card), "Countess of Lovelace");
    assert_eq!(at(&mut ui, "person/card/role"), role, "the same card");

    let card =
        rndr_core::ancestor_with::<rndr_core::AnchoredPopup>(ui.app().world(), role).unwrap();
    change(&mut ui, |s| s.card = false);
    assert!(!ui.app().world().is_alive(card), "the card went at once");
    assert!(rndr_kit::entity::<Shown>(ui.app().world(), "person").is_none());

    // A new target kind makes a new card over it.
    change(&mut ui, |s| {
        s.card = true;
        s.button = true;
    });
    ui.run("point person\nwait 300").unwrap();
    assert!(card_open(&mut ui));
}

#[test]
fn a_hover_card_needs_two_children() {
    #[derive(Default)]
    struct One;
    impl UiConsumer for One {
        type Action = ();
        #[view]
        fn view(&self) -> View<()> {
            Column {
                lone: HoverCard { who: Text("Ada") },
                blank: HoverCard {
                    label: " ",
                    who: Text("Ada"),
                    card: Text("More"),
                },
            }
        }
        fn handle(&mut self, (): (), _: &mut Cx<Self>) {}
    }
    let ui = Harness::new(One);
    let tree = ui.tree();
    assert!(tree.contains("! lone: InvalidProps"), "{tree}");
    assert!(tree.contains("! blank: InvalidProps"), "{tree}");
}
