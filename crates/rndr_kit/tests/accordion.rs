//! `Accordion`: sections the user opens and closes, and the app's `open`.

use rndr_core::{Entity, Label, SelectionAccess, World};
use rndr_kit::{view, Cx, Harness, UiConsumer, View};

struct Faq {
    /// Whether the app has each section open: ship, back, then the extras.
    open: [bool; 2],
    /// Whether the app follows what the user does.
    keep: bool,
    single: bool,
    extra: Vec<u32>,
    heard: Vec<(&'static str, bool)>,
    other: u32,
}

#[derive(Clone)]
enum Act {
    Toggle(&'static str, bool),
    OpenAll,
    Add(u32),
    Drop,
    Other,
}

impl UiConsumer for Faq {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            height: Fill,
            bar: Row {
                all: Button("Open all", on_press = OpenAll),
                add: Button("Add", on_press = Add(self.extra.len() as u32 + 1)),
                drop: Button("Drop", on_press = Drop),
                other: Button("Other {self.other}", on_press = Other),
            },
            faq: Accordion {
                single: self.single,
                ship: AccordionSection {
                    title: "When does it ship?",
                    open: self.open[0],
                    on_toggle: Toggle("ship"),
                    answer: Text("Within two days."),
                    note: TextField("Note"),
                },
                back: if self.extra.len() < 9 {
                    AccordionSection {
                        title: "Can I send it back?",
                        open: self.open[1],
                        on_toggle: Toggle("back"),
                        answer: Text("Within thirty days."),
                        ask: Button("Ask", on_press = Other),
                    }
                },
                more: for n in &self.extra {
                    AccordionSection {
                        key: *n,
                        title: "Extra {n}",
                        answer: Text("More about {n}"),
                    }
                },
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Toggle(which, open) => {
                self.heard.push((which, open));
                if self.keep {
                    let at = if which == "ship" { 0 } else { 1 };
                    self.open[at] = open;
                }
            }
            Act::OpenAll => self.open = [true, true],
            Act::Add(n) => self.extra.insert(0, n),
            Act::Drop => {
                self.extra.pop();
            }
            Act::Other => self.other += 1,
        }
    }
}

fn faq(keep: bool, single: bool) -> Harness<Faq> {
    let screen = Faq {
        open: [false, false],
        keep,
        single,
        extra: Vec::new(),
        heard: Vec::new(),
        other: 0,
    };
    let mut ui = Harness::build(screen, (480.0, 640.0), |_| {});
    ui.frame();
    ui
}

fn at(ui: &mut Harness<Faq>, path: &str) -> Entity {
    rndr_kit::entity::<Faq>(ui.app().world(), path).unwrap_or_else(|| panic!("no `{path}`"))
}

/// Whether the section whose header is at `path` shows as open.
fn is_open(ui: &mut Harness<Faq>, path: &str) -> bool {
    let header = at(ui, path);
    let world: &World = ui.app().world();
    let access = world.get::<SelectionAccess>(header).expect("a disclosure");
    access.expanded.expect("an expanded state")
}

#[test]
fn a_press_on_a_header_opens_and_closes_its_section() {
    let mut ui = faq(true, false);
    assert!(!is_open(&mut ui, "faq/ship"));
    ui.press("faq/ship").unwrap();
    assert!(is_open(&mut ui, "faq/ship"));
    assert!(!is_open(&mut ui, "faq/back"));
    ui.press("faq/ship").unwrap();
    assert!(!is_open(&mut ui, "faq/ship"));
    assert_eq!(ui.screen().heard, [("ship", true), ("ship", false)]);
    assert!(
        ui.tree()
            .contains("ship: AccordionSection \"When does it ship?\" [closed] [on_toggle]"),
        "{}",
        ui.tree()
    );
}

#[test]
fn open_says_how_a_section_starts() {
    let screen = Faq {
        open: [false, true],
        keep: true,
        single: false,
        extra: Vec::new(),
        heard: Vec::new(),
        other: 0,
    };
    let mut ui = Harness::build(screen, (480.0, 640.0), |_| {});
    ui.frame();
    assert!(is_open(&mut ui, "faq/back"));
    assert!(!is_open(&mut ui, "faq/ship"));
    ui.press("faq/back/ask").unwrap();
}

#[test]
fn a_new_open_from_the_app_moves_its_sections() {
    let mut ui = faq(true, false);
    ui.press("bar/all").unwrap();
    assert!(is_open(&mut ui, "faq/ship"));
    assert!(is_open(&mut ui, "faq/back"));
    assert!(
        ui.screen().heard.is_empty(),
        "the app's own open is not sent back"
    );
}

#[test]
fn the_same_open_again_leaves_the_users_choice() {
    // The app hears toggles but keeps its own `open`: the user's holds.
    let mut ui = faq(false, false);
    ui.press("faq/back").unwrap();
    assert!(is_open(&mut ui, "faq/back"));
    ui.press("bar/other").unwrap();
    assert!(is_open(&mut ui, "faq/back"), "a re-render closed it");
    assert_eq!(ui.screen().heard, [("back", true)]);
}

#[test]
fn single_opens_one_at_a_time() {
    // The app ignores toggles, so this is the accordion's own doing.
    let mut ui = faq(false, true);
    ui.press("faq/ship").unwrap();
    ui.press("faq/back").unwrap();
    assert!(is_open(&mut ui, "faq/back"));
    assert!(!is_open(&mut ui, "faq/ship"));
    assert!(
        ui.tree().contains("faq: Accordion [single]"),
        "{}",
        ui.tree()
    );
}

#[test]
fn single_tells_the_app_which_section_closed() {
    // The app keeps `open` from what it hears: opening one closes the other.
    let mut ui = faq(true, true);
    ui.press("faq/ship").unwrap();
    ui.press("faq/back").unwrap();
    assert_eq!(
        ui.screen().heard,
        [("ship", true), ("ship", false), ("back", true)]
    );
    assert_eq!(ui.screen().open, [false, true]);
    ui.press("bar/other").unwrap();
    assert!(is_open(&mut ui, "faq/back"));
    assert!(!is_open(&mut ui, "faq/ship"));
    // Closing the open one closes only it.
    ui.press("faq/back").unwrap();
    assert_eq!(ui.screen().open, [false, false]);
    assert_eq!(ui.screen().heard.len(), 4);
}

#[test]
fn a_closed_body_keeps_what_is_in_it() {
    let mut ui = faq(true, false);
    ui.press("faq/ship").unwrap();
    ui.type_text("faq/ship/note", "half").unwrap();
    let note = at(&mut ui, "faq/ship/note");
    ui.press("faq/ship").unwrap();
    ui.wait(600);
    // A closed body is out of reach.
    assert!(ui.press("faq/back/ask").is_err());
    ui.press("faq/ship").unwrap();
    assert_eq!(at(&mut ui, "faq/ship/note"), note);
    let text = &ui.app().world().get::<Label>(note).unwrap().text;
    assert_eq!(text, "half");
}

#[test]
fn bodies_survive_sections_coming_and_going() {
    let mut ui = faq(true, false);
    ui.press("faq/ship").unwrap();
    ui.type_text("faq/ship/note", "kept").unwrap();
    let note = at(&mut ui, "faq/ship/note");
    // A new section rebuilds rndr_ui's; bodies go back in their own, and
    // each section keeps its state by key, not by place.
    ui.press("bar/add").unwrap();
    ui.press("faq/more/1").unwrap();
    ui.press("bar/add").unwrap();
    ui.wait(600);
    assert!(is_open(&mut ui, "faq/ship"));
    assert!(is_open(&mut ui, "faq/more/1"));
    assert!(!is_open(&mut ui, "faq/more/2"));
    assert_eq!(at(&mut ui, "faq/ship/note"), note);
    assert_eq!(ui.app().world().get::<Label>(note).unwrap().text, "kept");
    let parent = |ui: &mut Harness<Faq>, e| {
        ui.app()
            .world()
            .get::<rndr_core::Parent>(e)
            .map(|p| p.entity)
    };
    let column = parent(&mut ui, note).unwrap();
    assert!(parent(&mut ui, column).is_some(), "the body was left out");
    // The keyed sections are pressed by slot and key.
    ui.press("faq/more/2").unwrap();
    assert!(is_open(&mut ui, "faq/more/2"));
    assert!(
        ui.tree().contains("[2] AccordionSection \"Extra 2\""),
        "{}",
        ui.tree()
    );
    // One leaving takes its body with it.
    let body = at(&mut ui, "faq/more/1/answer");
    ui.press("bar/drop").unwrap();
    assert!(rndr_kit::entity::<Faq>(ui.app().world(), "faq/more/1").is_none());
    assert!(!ui.app().world().is_alive(body));
    assert!(is_open(&mut ui, "faq/more/2"));
    assert!(is_open(&mut ui, "faq/ship"));
    assert!(
        ui.tree().contains("answer: Text \"More about 2\""),
        "{}",
        ui.tree()
    );
}

struct Odd {
    twice: bool,
}

impl UiConsumer for Odd {
    type Action = ();

    #[view]
    fn view(&self) -> View<()> {
        Column {
            twice: if self.twice {
                Accordion {
                    rows: for n in [1, 1] {
                        AccordionSection {
                            key: n,
                            title: "One",
                        }
                    },
                }
            },
            stray: if !self.twice {
                Accordion {
                    text: Text("Not a section"),
                }
            },
        }
    }

    fn handle(&mut self, _: (), _: &mut Cx<Self>) {}
}

#[test]
fn a_repeated_key_or_a_stray_child_is_a_problem() {
    let mut ui = Harness::build(Odd { twice: true }, (400.0, 400.0), |_| {});
    ui.frame();
    assert!(
        ui.tree().contains("! twice/rows/1: IdentityConflict"),
        "{}",
        ui.tree()
    );
    let mut ui = Harness::build(Odd { twice: false }, (400.0, 400.0), |_| {});
    ui.frame();
    assert!(ui.tree().contains("! stray: InvalidProps"), "{}", ui.tree());
}
