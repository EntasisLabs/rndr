//! A group chat: who is here as avatars, the conversation between them, and
//! a composer to write in, which Enter or its send button sends. Messages
//! one person sends close together form a run, each new day gets a
//! heading, and the thread stays at the newest message. Run with `--help`
//! to drive it without a window.
use rndr_kit::{view, AvatarStatus, Cx, Shell, UiConsumer, View};

struct Said {
    id: u32,
    who: &'static str,
    text: String,
    /// Minutes since the start of the first day.
    at: i64,
}

struct Chat {
    said: Vec<Said>,
    draft: String,
    /// Minutes since the start of the first day, now.
    now: i64,
}

#[derive(Clone)]
enum Act {
    Draft(String),
    Send(String),
}

/// Who is in the room, and whether they are around.
const PEOPLE: [(&str, AvatarStatus); 4] = [
    ("Ada", AvatarStatus::Online),
    ("Grace", AvatarStatus::Online),
    ("Alan", AvatarStatus::Away),
    ("Hedy", AvatarStatus::Offline),
];

fn day(at: i64) -> &'static str {
    if at < 24 * 60 {
        "Yesterday"
    } else {
        "Today"
    }
}

fn time(at: i64) -> String {
    let minutes = at.rem_euclid(24 * 60);
    format!("{}:{:02}", minutes / 60, minutes % 60)
}

impl UiConsumer for Chat {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            height: Fill,
            top: Row {
                gap: 12,
                padding: 12,
                align: Center,
                title: Text("Analytical engines", role = Heading),
                push: Spacer,
                here: Avatars {
                    max: 3,
                    people: for (name, status) in PEOPLE {
                        Avatar(name, key = name, status = status)
                    },
                },
            },
            line: Divider,
            chat: Conversation {
                label: "Analytical engines",
                names: true,
                messages: for m in &self.said {
                    Message(
                        &m.text,
                        key = m.id,
                        own = m.who == "Ada",
                        sender = m.who,
                        at = m.at * 60,
                        day = day(m.at),
                        time = time(m.at),
                    )
                },
            },
            write: Row {
                gap: 8,
                padding: 12,
                align: Center,
                me: Avatar("Ada", size = 28),
                draft: Composer(
                    "Message",
                    value = &self.draft,
                    placeholder = "Write to the room",
                    on_change = Draft,
                    on_submit = Send,
                ),
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Draft(text) => self.draft = text,
            Act::Send(text) => {
                let text = text.trim().to_string();
                if text.is_empty() {
                    return;
                }
                self.now += 1;
                let id = self.said.len() as u32 + 1;
                self.said.push(Said {
                    id,
                    who: "Ada",
                    text,
                    at: self.now,
                });
                self.draft.clear();
            }
        }
    }
}

fn main() {
    let lines = [
        (
            "Grace",
            "Did anyone get the loom cards working?",
            21 * 60 + 5,
        ),
        ("Alan", "Only the first hundred.", 21 * 60 + 7),
        ("Alan", "The rest jam halfway.", 21 * 60 + 8),
        (
            "Ada",
            "I'll look at the punch spacing tomorrow.",
            21 * 60 + 30,
        ),
        ("Grace", "Morning! Any luck?", 24 * 60 + 9 * 60 + 2),
        ("Grace", "I can bring a spare reader.", 24 * 60 + 9 * 60 + 3),
    ];
    let said = lines
        .iter()
        .zip(1..)
        .map(|(&(who, text, at), id)| Said {
            id,
            who,
            text: text.into(),
            at,
        })
        .collect();
    let chat = Chat {
        said,
        draft: String::new(),
        now: 24 * 60 + 9 * 60 + 10,
    };
    Shell::new(chat).title("Chat").size(560.0, 640.0).run();
}
