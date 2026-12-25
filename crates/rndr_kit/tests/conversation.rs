//! `Conversation` and `Message`, `Avatar` and `Avatars`.

use rndr_kit::{view, Cx, Harness, UiConsumer, View};

struct Said {
    id: u32,
    own: bool,
    who: &'static str,
    text: String,
    at: i64,
}

struct Chat {
    said: Vec<Said>,
    here: Vec<&'static str>,
    twice: bool,
}

#[derive(Clone)]
enum Act {
    Send,
    Older,
}

impl UiConsumer for Chat {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            height: Fill,
            top: Row {
                me: Avatar("Ada Lovelace", size = 40, status = Online),
                here: Avatars {
                    max: 2,
                    people: for name in &self.here {
                        Avatar(*name, key = *name)
                    },
                },
                send: Button("Send", on_press = Send),
                older: Button("Older", on_press = Older),
            },
            chat: Conversation {
                label: "Chat with Ana",
                names: true,
                messages: for m in &self.said {
                    Message(
                        &m.text,
                        key = m.id,
                        own = m.own,
                        sender = m.who,
                        at = m.at,
                        day = "Today",
                        time = "9:4{m.id}",
                    )
                },
                again: if self.twice {
                    Text("not a message")
                },
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Send => {
                let id = self.said.len() as u32 + 1;
                self.said.push(Said {
                    id,
                    own: true,
                    who: "Ada",
                    text: format!("Reply {id}"),
                    at: 120 * id as i64,
                });
            }
            Act::Older => self.said.insert(
                0,
                Said {
                    id: 100,
                    own: true,
                    who: "Ada",
                    text: "Earlier".into(),
                    at: -9000,
                },
            ),
        }
    }
}

fn chat(twice: bool) -> Harness<Chat> {
    let said = vec![
        Said {
            id: 1,
            own: false,
            who: "Ana",
            text: "Hi!".into(),
            at: 0,
        },
        Said {
            id: 2,
            own: false,
            who: "Ana",
            text: "Are you there?".into(),
            at: 30,
        },
    ];
    let screen = Chat {
        said,
        here: vec!["Ana", "Ben", "Cy", "Di"],
        twice,
    };
    let mut ui = Harness::build(screen, (480.0, 600.0), |_| {});
    ui.frame();
    ui
}

fn spoken(ui: &mut Harness<Chat>, path: &str) -> String {
    let world = ui.app().world();
    let entity = rndr_kit::entity::<Chat>(world, path).unwrap();
    world
        .get::<rndr_core::Semantics>(entity)
        .and_then(|s| s.name.clone())
        .unwrap_or_default()
}

#[test]
fn messages_keep_their_bubbles_as_more_arrive() {
    let mut ui = chat(false);
    let first = rndr_kit::entity::<Chat>(ui.app().world(), "chat/messages/1").unwrap();
    ui.press("top/send").unwrap();
    let world = ui.app().world();
    assert_eq!(
        rndr_kit::entity::<Chat>(world, "chat/messages/1"),
        Some(first)
    );
    assert!(rndr_kit::entity::<Chat>(world, "chat/messages/3").is_some());
    let tree = ui.tree();
    assert!(
        tree.contains("Conversation \"Chat with Ana\" [names]"),
        "{tree}"
    );
    assert!(
        tree.contains(
            "[3] Message \"Reply 3\" [own] sender=\"Ada\" at=360 day=\"Today\" time=\"9:43\""
        ),
        "{tree}"
    );
}

#[test]
fn older_messages_above_leave_the_others_alone() {
    let mut ui = chat(false);
    let world = ui.app().world();
    let first = rndr_kit::entity::<Chat>(world, "chat/messages/1").unwrap();
    let second = rndr_kit::entity::<Chat>(world, "chat/messages/2").unwrap();
    ui.press("top/older").unwrap();
    let world = ui.app().world();
    assert_eq!(
        rndr_kit::entity::<Chat>(world, "chat/messages/1"),
        Some(first)
    );
    assert_eq!(
        rndr_kit::entity::<Chat>(world, "chat/messages/2"),
        Some(second)
    );
    let older = rndr_kit::entity::<Chat>(world, "chat/messages/100").unwrap();
    assert!(![first, second].contains(&older));
}

#[test]
fn avatars_read_as_people() {
    let mut ui = chat(false);
    assert_eq!(spoken(&mut ui, "top/me"), "Ada Lovelace, online");
    assert_eq!(spoken(&mut ui, "top/here"), "Ana, Ben and 2 others");
    assert!(
        ui.tree()
            .contains("Avatar \"Ada Lovelace\" size=40 status=Online"),
        "{}",
        ui.tree()
    );
}

#[test]
fn a_group_shows_who_is_talking() {
    let mut ui = chat(false);
    ui.wait(300);
    let world = ui.app().world();
    let root = rndr_kit::entity::<Chat>(world, "chat").unwrap();
    let mut stack = vec![root];
    let mut labels = Vec::new();
    // Shown labels: what is hidden, and all under it, doesn't count.
    while let Some(e) = stack.pop() {
        if world.has::<rndr_core::Hidden>(e) {
            continue;
        }
        if let Some(label) = world.get::<rndr_core::Label>(e) {
            labels.push(label.text.clone());
        }
        stack.extend(rndr_core::children_of(world, e));
    }
    assert!(labels.iter().any(|l| l == "Ana"), "{labels:?}");
}

#[test]
fn a_conversation_holds_only_messages() {
    let ui = chat(true);
    assert!(ui.tree().contains("! chat: InvalidProps"), "{}", ui.tree());
}
