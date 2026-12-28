//! `Composer`: a draft the app follows, sent by Enter or the send button.

use rndr_core::Label;
use rndr_kit::{view, Cx, Harness, UiConsumer, View};

struct Chat {
    draft: String,
    sent: Vec<String>,
    changes: usize,
    enabled: bool,
    /// Whether the app clears its draft when one is sent.
    clear: bool,
    other: u32,
}

#[derive(Clone)]
enum Act {
    Draft(String),
    Send(String),
    Prefill,
    Other,
    Shortcut,
}

impl UiConsumer for Chat {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            height: Fill,
            bar: Row {
                prefill: Button("Prefill", on_press = Prefill),
                other: Button("Other {self.other}", on_press = Other),
                hotkey: Shortcut("j", on_press = Shortcut),
            },
            write: Composer(
                "Message",
                value = &self.draft,
                placeholder = "Write to the room",
                enabled = self.enabled,
                on_change = Draft,
                on_submit = Send,
            ),
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Draft(text) => {
                self.changes += 1;
                self.draft = text;
            }
            Act::Send(text) => {
                self.sent.push(text);
                if self.clear {
                    self.draft.clear();
                }
            }
            Act::Prefill => self.draft = "Hello there".into(),
            Act::Other => self.other += 1,
            Act::Shortcut => self.sent.push("shortcut".into()),
        }
    }
}

fn chat(enabled: bool) -> Harness<Chat> {
    let screen = Chat {
        draft: String::new(),
        sent: Vec::new(),
        changes: 0,
        enabled,
        clear: true,
        other: 0,
    };
    let mut ui = Harness::build(screen, (480.0, 320.0), |_| {});
    ui.frame();
    ui
}

fn field_text(ui: &mut Harness<Chat>) -> String {
    let world = ui.app().world();
    let field = rndr_kit::entity::<Chat>(world, "write").unwrap();
    world.get::<Label>(field).unwrap().text.clone()
}

#[test]
fn typing_follows_the_draft_and_enter_sends_it() {
    let mut ui = chat(true);
    ui.type_text("write", "Hi all").unwrap();
    assert_eq!(ui.screen().draft, "Hi all");
    ui.key("enter").unwrap();
    ui.frame();
    assert_eq!(ui.screen().sent, ["Hi all"]);
    assert_eq!(field_text(&mut ui), "");
    assert_eq!(ui.screen().draft, "");
    assert!(
        ui.tree().contains(
            "write: Composer \"Message\" value=\"\" placeholder=\"Write to the room\" [on_change] [on_submit]"
        ),
        "{}",
        ui.tree()
    );
}

#[test]
fn the_send_button_sends_too() {
    let mut ui = chat(true);
    ui.type_text("write", "By button").unwrap();
    ui.press("write/send").unwrap();
    ui.frame();
    assert_eq!(ui.screen().sent, ["By button"]);
    assert_eq!(field_text(&mut ui), "");
}

#[test]
fn a_blank_draft_is_not_sent() {
    let mut ui = chat(true);
    ui.type_text("write", "   ").unwrap();
    ui.key("enter").unwrap();
    ui.frame();
    assert!(
        ui.press("write/send").is_err(),
        "a blank draft can't be sent"
    );
    assert!(ui.screen().sent.is_empty());
}

#[test]
fn a_new_value_from_the_app_replaces_the_draft() {
    let mut ui = chat(true);
    ui.type_text("write", "typed").unwrap();
    ui.press("bar/other").unwrap();
    assert_eq!(
        field_text(&mut ui),
        "typed",
        "the same value leaves it alone"
    );
    ui.press("bar/prefill").unwrap();
    assert_eq!(field_text(&mut ui), "Hello there");
    assert_eq!(
        ui.screen().changes,
        1,
        "the app's own value is not sent back"
    );
}

#[test]
fn shortcuts_wait_while_it_is_typed_in() {
    let mut ui = chat(true);
    ui.type_text("write", "a").unwrap();
    ui.key("j").unwrap();
    assert!(ui.screen().sent.is_empty(), "{:?}", ui.screen().sent);
    assert_eq!(ui.screen().draft, "aj");
    // Arrows move the caret, not focus.
    ui.key("left").unwrap();
    ui.key("up").unwrap();
    ui.key("left").unwrap();
    ui.type_text("write", "X").unwrap();
    assert_eq!(ui.screen().draft, "Xaj");
    assert_eq!(ui.focused().as_deref(), Some("write"));
}

#[test]
fn a_disabled_composer_takes_nothing() {
    let mut ui = chat(false);
    let _ = ui.type_text("write", "nope");
    assert_eq!(field_text(&mut ui), "", "a disabled field took typing");
    ui.key("enter").unwrap();
    ui.frame();
    assert!(ui.press("write/send").is_err());
    assert!(ui.screen().sent.is_empty());
    assert_eq!(ui.screen().changes, 0);
    assert_eq!(field_text(&mut ui), "", "a disabled field took typing");
    assert!(ui.tree().contains("[disabled]"), "{}", ui.tree());
    // Enabled again, it takes typing.
    rndr_kit::update::<Chat, _>(ui.app().world_mut(), |chat| chat.enabled = true);
    ui.type_text("write", "now").unwrap();
    assert_eq!(ui.screen().draft, "now");
}

#[test]
fn the_view_types_and_sends_without_a_window() {
    let ui = chat(true);
    let view = ui.screen().view();
    assert!(matches!(view.input("write", "x"), Some(Act::Draft(t)) if t == "x"));
    assert!(matches!(view.submit("write", "go"), Some(Act::Send(t)) if t == "go"));
    assert!(view.submit("write", "  ").is_none());
    let off = chat(false);
    assert!(off.screen().view().submit("write", "go").is_none());
}
