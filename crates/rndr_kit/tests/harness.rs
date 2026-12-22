//! Scripts drive a screen through core's input, and failures say where and why.

use rndr_kit::{view, Harness, UiConsumer, View};

#[derive(Default)]
struct Notes {
    draft: String,
    notes: Vec<String>,
}

#[derive(Clone)]
enum Act {
    Draft(String),
    Save(String),
    Clear,
}

impl UiConsumer for Notes {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            gap: 8,
            draft: TextField(
                "Note",
                value = &self.draft,
                on_change = Draft,
                on_submit = Save,
            ),
            notes: for (i, note) in self.notes.iter().enumerate() {
                Text(note, key = i)
            },
            clear: if !self.notes.is_empty() {
                Button("Clear", on_press = Clear)
            },
        }
    }

    fn handle(&mut self, action: Act) {
        match action {
            Act::Draft(text) => self.draft = text,
            Act::Save(text) => {
                self.notes.push(text);
                self.draft.clear();
            }
            Act::Clear => self.notes.clear(),
        }
    }
}

#[test]
fn a_script_types_presses_and_checks() {
    let mut ui = Harness::build(Notes::default(), (320.0, 240.0), |_| {});
    let printed = ui
        .run(
            "# a comment line
             type draft one
             key enter
             type draft \"two words\"
             key enter
             expect notes/1 \"two words\"   # and a trailing comment
             expect draft value=\"\"
             press clear
             wait 600
             gone notes/0
             gone clear
             tree",
        )
        .unwrap();
    assert!(ui.screen().notes.is_empty());
    assert!(printed.starts_with("Column gap=8 @0,0 320x"), "{printed}");
    assert!(
        printed.contains("draft: TextField \"Note\" value=\"\""),
        "{printed}"
    );
}

#[test]
fn keys_move_the_caret_before_typing() {
    let mut ui = Harness::new(Notes::default());
    ui.run("type draft ac\nkey left\ntype draft b\nkey home\ntype draft >")
        .unwrap();
    assert_eq!(ui.screen().draft, ">abc");
}

#[test]
fn the_tree_marks_nodes_with_no_room() {
    let ui = Harness::build(Notes::default(), (0.0, 0.0), |_| {});
    assert!(ui.tree().contains("(empty)"), "{}", ui.tree());
    let mut ui = Harness::new(Notes::default());
    assert!(!ui.run("tree").unwrap().contains("(empty)"));
}

#[test]
fn failures_name_the_line_and_what_is_there() {
    let mut ui = Harness::new(Notes::default());
    let fail = |ui: &mut Harness<Notes>, script: &str| ui.run(script).unwrap_err().to_string();

    let error = fail(&mut ui, "type draft a\nkey enter\npress notes/0/x");
    assert_eq!(
        error,
        "line 3: `press notes/0/x`: nothing at `notes/0/x`; there is notes/0"
    );
    let near = fail(&mut ui, "press clera");
    assert!(near.ends_with("there is clear, draft, notes/…"), "{near}");
    assert!(fail(&mut ui, "press notes/0").contains("can't be pressed"));
    assert!(fail(&mut ui, "type clear hi").contains("not a text field"));
    assert!(fail(&mut ui, "key hyper+a").contains("`hyper` is not a modifier"));
    assert!(fail(&mut ui, "key f13").contains("no key `f13`"));
    assert!(fail(&mut ui, "wait soon").contains("not a number"));
    assert!(fail(&mut ui, "click clear").contains("no command `click`"));
    assert!(fail(&mut ui, "expect notes/0 b").contains("does not contain `b`"));
    assert!(fail(&mut ui, "gone notes/0").contains("still on screen"));
    assert!(fail(&mut ui, "snap a.png").contains("needs the `desktop` feature"));
}
