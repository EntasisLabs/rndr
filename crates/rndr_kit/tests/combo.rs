//! `ComboBox`: typing filters the options, a pick sends the app's value,
//! and free text reaches the app where it takes it.

use rndr_kit::{view, Cx, Harness, UiConsumer, View};
use rndr_ui::collections::VirtualViewHandle;

#[derive(Default)]
struct Trip {
    city: Option<u32>,
    /// Whether the app takes the user's pick.
    refuse: bool,
    /// Typing a city clears the one picked.
    clear_on_type: bool,
    typed: Vec<String>,
    font: String,
    fonts_sent: Vec<String>,
    other: u32,
    name: String,
    locked: bool,
    tried: bool,
    sent: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Act {
    Pick(u32),
    Typed(String),
    Font(String),
    FontSent(String),
    Lisbon,
    Other,
    Name(String),
    Submit,
}

const CITIES: [(u32, &str); 4] = [(1, "Lisbon"), (2, "Oslo"), (3, "Kyoto"), (4, "Kingston")];

impl Trip {
    fn city_error(&self) -> Option<&'static str> {
        (self.tried && self.city.is_none()).then_some("Pick a city")
    }

    fn name_error(&self) -> Option<&'static str> {
        (self.tried && self.name.is_empty()).then_some("Enter your name")
    }
}

impl UiConsumer for Trip {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            gap: 8,
            bar: Row {
                lisbon: Button("Lisbon", on_press = Lisbon),
                other: Button("Other {self.other}", on_press = Other),
            },
            form: Form {
                gap: 8,
                submit: "Book",
                on_submit: Submit,
                city: ComboBox(
                    "City",
                    options = CITIES,
                    selected = self.city,
                    placeholder = "Type a city",
                    help = "Where to stay",
                    error = self.city_error(),
                    on_change = Pick,
                    on_text = Typed,
                ),
                name: TextField(
                    "Name",
                    value = &self.name,
                    error = self.name_error(),
                    on_change = Name,
                ),
            },
            font: ComboBox(
                "Font",
                options = [
                    ("serif", "Georgia"),
                    ("sans", "Helvetica"),
                    ("mono", "Menlo"),
                ],
                on_text = Font,
                on_submit = FontSent,
            ),
            locked: ComboBox(
                "Locked",
                options = CITIES,
                selected = 2,
                width = 200,
                enabled = !self.locked,
                on_change = Pick,
            ),
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Pick(id) if !self.refuse => self.city = Some(id),
            Act::Pick(_) => {}
            Act::Typed(text) => {
                if self.clear_on_type {
                    self.city = None;
                }
                self.typed.push(text);
            }
            Act::Font(text) => self.font = text,
            Act::FontSent(text) => self.fonts_sent.push(text),
            Act::Lisbon => self.city = Some(1),
            Act::Other => self.other += 1,
            Act::Name(name) => self.name = name,
            Act::Submit => {
                self.tried = true;
                self.sent = self.city.is_some() && !self.name.is_empty();
            }
        }
    }
}

fn trip(screen: Trip) -> Harness<Trip> {
    let mut ui = Harness::build(screen, (640.0, 640.0), |_| {});
    ui.frame();
    ui
}

/// What is in the field at `path`.
fn text(ui: &mut Harness<Trip>, path: &str) -> String {
    let world = ui.app().world();
    let field = rndr_kit::entity::<Trip>(world, path).unwrap();
    world.get::<rndr_core::Label>(field).unwrap().text.clone()
}

/// How many options the list at `path` shows, and whether it is open.
fn shown(ui: &mut Harness<Trip>, path: &str) -> (usize, bool) {
    let world = ui.app().world();
    let field = rndr_kit::entity::<Trip>(world, path).unwrap();
    let access = world.get::<rndr_core::SelectionAccess>(field).unwrap();
    let open = access.expanded == Some(true);
    // The field names its list only while the list is open.
    let rows = access
        .controls
        .map_or(0, |list| VirtualViewHandle { root: list }.len(world));
    (rows, open)
}

fn access(ui: &mut Harness<Trip>, path: &str) -> rndr_core::AccessDetails {
    let world = ui.app().world();
    let entity = rndr_kit::entity::<Trip>(world, path).unwrap();
    rndr_core::access_details(world, entity)
}

#[test]
fn placeholder_and_width_reach_the_field() {
    let mut ui = trip(Trip::default());
    let world = ui.app().world();
    let placeholder = |path| {
        let field = rndr_kit::entity::<Trip>(world, path).unwrap();
        world
            .get::<rndr_core::Placeholder>(field)
            .unwrap()
            .text
            .clone()
    };
    assert_eq!(placeholder("form/city"), "Type a city");
    // rndr_ui's own without one.
    assert_eq!(placeholder("font"), "Type to filter");
    let tree = ui.tree();
    let line = |name: &str| tree.lines().find(|l| l.contains(name)).unwrap().to_string();
    assert!(line("locked: ComboBox").ends_with("200x38"), "{tree}");
    assert!(line("font: ComboBox").ends_with("280x38"), "{tree}");
}

#[test]
fn choose_sends_the_apps_value_and_shows_its_label() {
    let mut ui = trip(Trip::default());
    ui.choose("form/city", "Kyoto").unwrap();
    assert_eq!(ui.screen().city, Some(3));
    assert_eq!(text(&mut ui, "form/city"), "Kyoto");
    assert!(!shown(&mut ui, "form/city").1, "a pick closes the list");
    // Picking is not typing.
    assert!(ui.screen().typed.is_empty(), "{:?}", ui.screen().typed);
    assert!(ui.choose("form/city", "Paris").is_err());
    // The view answers the same way.
    let view = ui.screen().view();
    assert_eq!(view.choose("form/city", "Oslo"), Some(Act::Pick(2)));
    assert_eq!(view.choose("form/city", "Paris"), None);
}

#[test]
fn typing_filters_the_options_and_enter_picks_the_first() {
    let mut ui = trip(Trip::default());
    assert_eq!(text(&mut ui, "form/city"), "");
    ui.type_text("form/city", "k").unwrap();
    assert_eq!(shown(&mut ui, "form/city"), (2, true), "Kyoto and Kingston");
    ui.type_text("form/city", "y").unwrap();
    assert_eq!(shown(&mut ui, "form/city"), (1, true));
    // Each edit reaches the app as text, with nothing picked yet.
    assert_eq!(ui.screen().typed, ["k", "ky"]);
    assert_eq!(ui.screen().city, None);
    ui.key("enter").unwrap();
    assert_eq!(ui.screen().city, Some(3));
    assert_eq!(text(&mut ui, "form/city"), "Kyoto");
    // Enter picked; it did not also submit the form.
    assert!(!ui.screen().tried);
}

#[test]
fn escape_puts_back_the_picked_label() {
    let mut ui = trip(Trip {
        city: Some(2),
        ..Trip::default()
    });
    assert_eq!(text(&mut ui, "form/city"), "Oslo");
    ui.run("type form/city xyz\nkey escape").unwrap();
    assert_eq!(text(&mut ui, "form/city"), "Oslo");
    assert_eq!(ui.screen().city, Some(2));
}

#[test]
fn the_app_has_the_last_word_on_what_is_picked() {
    // A pick the app does not take goes back to the app's choice.
    let mut ui = trip(Trip {
        city: Some(1),
        refuse: true,
        ..Trip::default()
    });
    ui.choose("form/city", "Oslo").unwrap();
    assert_eq!(ui.screen().city, Some(1));
    assert_eq!(text(&mut ui, "form/city"), "Lisbon");

    // A choice from the app shows without being sent back.
    let mut ui = trip(Trip::default());
    ui.choose("form/city", "Oslo").unwrap();
    ui.press("bar/lisbon").unwrap();
    assert_eq!(text(&mut ui, "form/city"), "Lisbon");
    assert_eq!(ui.screen().city, Some(1));
}

#[test]
fn an_update_leaves_a_draft_alone() {
    let mut ui = trip(Trip::default());
    ui.type_text("form/city", "Os").unwrap();
    ui.press("bar/other").unwrap();
    assert_eq!(ui.screen().other, 1);
    assert_eq!(text(&mut ui, "form/city"), "Os");

    // Clearing the picked city as the user types keeps what they typed.
    let mut ui = trip(Trip {
        city: Some(2),
        clear_on_type: true,
        ..Trip::default()
    });
    ui.type_text("form/city", "!").unwrap();
    assert_eq!(ui.screen().city, None);
    assert_eq!(text(&mut ui, "form/city"), "Oslo!");
}

#[test]
fn free_text_reaches_the_app() {
    let mut ui = trip(Trip::default());
    ui.type_text("font", "Comic").unwrap();
    assert_eq!(ui.screen().font, "Comic");
    assert_eq!(shown(&mut ui, "font").0, 0, "nothing matches");
    ui.key("enter").unwrap();
    assert_eq!(ui.screen().fonts_sent, ["Comic"]);

    // A box that only takes text hears a pick as its label.
    ui.choose("font", "Menlo").unwrap();
    assert_eq!(ui.screen().font, "Menlo");
    assert_eq!(text(&mut ui, "font"), "Menlo");
    ui.press("bar/other").unwrap();
    assert_eq!(text(&mut ui, "font"), "Menlo");
    let view = ui.screen().view();
    assert_eq!(view.input("font", "Ar"), Some(Act::Font("Ar".into())));
    assert_eq!(view.submit("font", "Ar"), Some(Act::FontSent("Ar".into())));
    assert_eq!(
        view.choose("font", "Georgia"),
        Some(Act::Font("Georgia".into()))
    );
}

#[test]
fn a_disabled_box_cannot_be_focused_or_changed() {
    let mut ui = trip(Trip {
        locked: true,
        ..Trip::default()
    });
    assert_eq!(text(&mut ui, "locked"), "Oslo");
    assert!(!access(&mut ui, "locked").focus);
    let err = ui.choose("locked", "Kyoto").unwrap_err();
    assert!(err.contains("disabled"), "{err}");
    assert_eq!(ui.screen().view().choose("locked", "Kyoto"), None);
    assert!(ui.tree().contains("[disabled]"));

    let mut ui = trip(Trip::default());
    assert!(access(&mut ui, "locked").focus);
}

#[test]
fn a_form_marks_it_invalid_and_focuses_it() {
    let mut ui = trip(Trip::default());
    assert_eq!(access(&mut ui, "form/city").description, "Where to stay");
    assert!(!access(&mut ui, "form/city").invalid);
    ui.press("form/submit").unwrap();
    assert!(ui.screen().tried);
    assert!(!ui.screen().sent);
    ui.run("expect focus form/city").unwrap();
    let city = access(&mut ui, "form/city");
    assert!(city.invalid);
    assert_eq!(city.description, "Pick a city");
    let tree = ui.tree();
    assert!(tree.contains("error=\"Pick a city\""), "{tree}");
    assert!(
        tree.contains("City"),
        "a form shows the label above: {tree}"
    );

    // Enter with the list closed sends the form, and focus goes to what
    // is still wrong.
    ui.choose("form/city", "Oslo").unwrap();
    assert!(!access(&mut ui, "form/city").invalid);
    ui.key("enter").unwrap();
    assert!(!ui.screen().sent);
    ui.run("expect focus form/name").unwrap();
    ui.run("type form/name Ada\npress form/submit").unwrap();
    assert!(ui.screen().sent);
}

#[test]
fn an_empty_label_is_a_problem() {
    struct Bad;
    impl UiConsumer for Bad {
        type Action = ();
        #[view]
        fn view(&self) -> View<()> {
            Column {
                pick: ComboBox(" ", options = [(1, "One")], on_change = |_| ()),
            }
        }
        fn handle(&mut self, (): (), _: &mut Cx<Self>) {}
    }
    let ui = Harness::new(Bad);
    assert!(ui.tree().contains("! pick: InvalidProps"), "{}", ui.tree());
}
