//! A team list: badges for each person's state and open work, a card with
//! more about someone when the pointer rests on them or they have focus,
//! and the screen's shortcuts as key chips. Run with `--help` to drive it
//! without a window.
use rndr_kit::{view, AvatarStatus, BadgeTone, Cx, Shell, UiConsumer, View};

struct Person {
    id: u32,
    name: &'static str,
    role: &'static str,
    about: &'static str,
    since: u32,
    status: AvatarStatus,
    state: (&'static str, BadgeTone),
    open: u32,
}

struct Team {
    people: Vec<Person>,
    find: String,
    pinged: Option<&'static str>,
}

#[derive(Clone)]
enum Act {
    Find(String),
    Focus,
    Ping(u32),
    Clear,
}

impl UiConsumer for Team {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        let find = self.find.to_lowercase();
        let shown: Vec<&Person> = self
            .people
            .iter()
            .filter(|p| p.name.to_lowercase().contains(&find))
            .collect();
        let open: u32 = self.people.iter().map(|p| p.open).sum();
        Column {
            gap: 12,
            padding: 16,
            height: Fill,
            head: Row {
                gap: 8,
                align: Center,
                title: Text("Team", role = Title),
                count: Badge("{shown.len()} people"),
                open: if open > 0 {
                    Badge("{open} open", tone = Accent)
                },
                push: Spacer,
                find: TextField(
                    "Find",
                    value = &self.find,
                    placeholder = "Find someone",
                    on_change = Find,
                ),
            },
            people: Column {
                gap: 6,
                rows: for p in shown {
                    Row {
                        key: p.id,
                        gap: 12,
                        align: Center,
                        person: HoverCard {
                            label: p.name,
                            who: Row {
                                gap: 8,
                                align: Center,
                                face: Avatar(p.name, size = 28, status = p.status),
                                name: Text(p.name),
                            },
                            card: Column {
                                gap: 8,
                                top: Row {
                                    gap: 10,
                                    align: Center,
                                    face: Avatar(p.name, size = 40, status = p.status),
                                    who: Column {
                                        name: Text(p.name, role = Heading),
                                        role: Text(p.role, role = Secondary),
                                    },
                                },
                                about: Text(p.about),
                                since: Text("On the team since {p.since}", role = Caption),
                            },
                        },
                        push: Spacer,
                        state: Badge(p.state.0, tone = p.state.1),
                        open: if p.open > 0 {
                            Badge("{p.open} open", tone = Accent)
                        },
                        ping: Button("Ping", variant = Quiet, on_press = Ping(p.id)),
                    }
                },
            },
            line: Divider,
            keys: Column {
                gap: 8,
                title: Text("Shortcuts", role = Heading),
                find: Row {
                    gap: 8,
                    align: Center,
                    what: Text("Find someone", role = Secondary),
                    push: Spacer,
                    keys: Keybind("Mod+K"),
                },
                clear: Row {
                    gap: 8,
                    align: Center,
                    what: Text("Mark all done", role = Secondary),
                    push: Spacer,
                    keys: Keybind("Mod+Shift+D"),
                },
                close: Row {
                    gap: 8,
                    align: Center,
                    what: Text("Put a card away", role = Secondary),
                    push: Spacer,
                    keys: Keybind("Escape"),
                },
            },
            pinged: if let Some(name) = self.pinged {
                Text("Pinged {name}", role = Secondary)
            },
            find_keys: Shortcut("Mod+K", on_press = Focus),
            clear_keys: Shortcut("Mod+Shift+D", on_press = Clear),
        }
    }

    fn handle(&mut self, action: Act, cx: &mut Cx<Self>) {
        match action {
            Act::Find(text) => self.find = text,
            Act::Focus => cx.focus("head/find"),
            Act::Ping(id) => self.pinged = self.people.iter().find(|p| p.id == id).map(|p| p.name),
            Act::Clear => self.people.iter_mut().for_each(|p| p.open = 0),
        }
    }
}

fn main() {
    let person = |id, name, role, about, since, status, state, open| Person {
        id,
        name,
        role,
        about,
        since,
        status,
        state,
        open,
    };
    let people = vec![
        person(
            1,
            "Ada Lovelace",
            "Analyst",
            "Writes the programs for the engine, and the notes that explain them.",
            1842,
            AvatarStatus::Online,
            ("Reviewing", BadgeTone::Info),
            3,
        ),
        person(
            2,
            "Grace Hopper",
            "Compilers",
            "Turns words into machine code, and finds the moth in relay 70.",
            1944,
            AvatarStatus::Busy,
            ("Shipping", BadgeTone::Success),
            1,
        ),
        person(
            3,
            "Alan Turing",
            "Theory",
            "Asks what can be computed at all, and builds the machine to check.",
            1936,
            AvatarStatus::Away,
            ("Blocked", BadgeTone::Warning),
            0,
        ),
        person(
            4,
            "Hedy Lamarr",
            "Radio",
            "Hops frequencies so the signal can't be jammed.",
            1941,
            AvatarStatus::Offline,
            ("Out", BadgeTone::Neutral),
            2,
        ),
    ];
    let team = Team {
        people,
        find: String::new(),
        pinged: None,
    };
    Shell::new(team).title("Team").size(640.0, 520.0).run();
}
