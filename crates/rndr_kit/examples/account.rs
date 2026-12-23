//! Tabs, each with its own panel, and a text area that grows with its text.
//! Run with `--help` to drive it without a window.
use rndr_kit::{view, Cx, Shell, UiConsumer, View};

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Profile,
    Notes,
    About,
}

struct Account {
    page: Page,
    name: String,
    age: f64,
    bio: String,
    notes: String,
}

#[derive(Clone)]
enum Act {
    Show(Page),
    Name(String),
    Age(f64),
    Bio(String),
    Notes(String),
}

impl UiConsumer for Account {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        let words = self.notes.split_whitespace().count();
        Column {
            height: Fill,
            tabs: Tabs {
                label: "Account",
                selected: self.page,
                on_select: Show,
                profile: Tab {
                    label: "Profile",
                    value: Page::Profile,
                    gap: 12,
                    padding: 16,
                    name: TextField("Name", value = &self.name, on_change = Name),
                    age: NumberField(
                        "Age",
                        value = self.age,
                        min = 13,
                        max = 120,
                        on_change = Age,
                    ),
                    bio: TextArea(
                        "Bio",
                        value = &self.bio,
                        placeholder = "A line or two about you",
                        on_change = Bio,
                    ),
                },
                notes: Tab {
                    label: "Notes",
                    value: Page::Notes,
                    gap: 8,
                    padding: 16,
                    notes: TextArea(
                        "Notes",
                        value = &self.notes,
                        min_lines = 6,
                        max_lines = 12,
                        on_change = Notes,
                    ),
                    count: Text("{words} words", role = Secondary),
                },
                about: Tab {
                    label: "About",
                    value: Page::About,
                    padding: 16,
                    version: Text("rndr_kit example", role = Secondary),
                },
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Show(page) => self.page = page,
            Act::Name(name) => self.name = name,
            Act::Age(age) => self.age = age,
            Act::Bio(bio) => self.bio = bio,
            Act::Notes(notes) => self.notes = notes,
        }
    }
}

fn main() {
    let account = Account {
        page: Page::Profile,
        name: "Ada".into(),
        age: 36.0,
        bio: String::new(),
        notes: String::new(),
    };
    Shell::new(account)
        .title("Account")
        .size(420.0, 420.0)
        .run();
}
