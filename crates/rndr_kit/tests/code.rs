//! `CodeEditor` over a document the kit keeps, and `Diff` of two texts.

use rndr_core::editing::{attached_source, SourceDocuments};
use rndr_core::World;
use rndr_kit::{view, Cx, Harness, UiConsumer, View};
use rndr_ui::diff::DiffHandle;

struct Source {
    saved: String,
    text: String,
    log: Vec<String>,
    editing: bool,
}

#[derive(Clone)]
enum Act {
    Edit(String),
    Reset,
    Save,
    Close,
}

impl UiConsumer for Source {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            height: Fill,
            bar: Row {
                reset: Button("Reset", on_press = Reset),
                save: Button("Save", on_press = Save),
                close: Button("Close", on_press = Close),
            },
            code: if self.editing {
                CodeEditor(
                    "main.rs",
                    value = &self.text,
                    on_change = Edit,
                    height = 160,
                )
            },
            diff: Diff(
                "Changes",
                before = &self.saved,
                after = &self.text,
                context = 1,
            ),
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Edit(text) => {
                self.log.push(text.clone());
                self.text = text;
            }
            Act::Reset => self.text = "fn reset() {}\n".into(),
            Act::Save => self.saved = self.text.clone(),
            Act::Close => self.editing = false,
        }
    }
}

const START: &str = "fn main() {\n    hello();\n}\n";

fn source() -> Harness<Source> {
    let screen = Source {
        saved: START.into(),
        text: START.into(),
        log: Vec::new(),
        editing: true,
    };
    let mut ui = Harness::build(screen, (600.0, 500.0), |_| {});
    ui.frame();
    ui
}

fn world(ui: &mut Harness<Source>) -> &World {
    ui.app().world()
}

/// What the editor's document holds.
fn shown(ui: &mut Harness<Source>) -> String {
    let world = world(ui);
    let editor = rndr_kit::entity::<Source>(world, "code").expect("the editor is on screen");
    let doc = attached_source(world, editor).expect("the editor has a document");
    let docs = world.resource::<SourceDocuments>().unwrap();
    docs.get(doc).unwrap().text().to_string()
}

fn diff_rows(ui: &mut Harness<Source>) -> usize {
    let root = rndr_kit::entity::<Source>(world(ui), "diff").unwrap();
    DiffHandle { root }.len(world(ui))
}

#[test]
fn typing_sends_the_whole_text_and_undo_takes_it_back() {
    let mut ui = source();
    assert_eq!(shown(&mut ui), START);
    // The caret starts at the end.
    ui.type_text("code", "// end").unwrap();
    let typed = format!("{START}// end");
    assert_eq!(ui.screen().log.last(), Some(&typed));
    assert_eq!(ui.screen().text, typed);
    // The app's echo of what it heard changes nothing.
    assert_eq!(shown(&mut ui), typed);
    // Undo goes back a step at a time, and the app hears each one.
    for _ in 0..8 {
        if ui.screen().text == START {
            break;
        }
        ui.key("Mod+Z").unwrap();
    }
    assert_eq!(ui.screen().text, START, "{:?}", ui.screen().log);
    assert!(ui.screen().log.len() >= 2, "{:?}", ui.screen().log);
    assert_eq!(shown(&mut ui), START);
}

#[test]
fn a_new_value_replaces_the_text() {
    let mut ui = source();
    ui.press("bar/reset").unwrap();
    assert_eq!(shown(&mut ui), "fn reset() {}\n");
    // What the app gave is not sent back to it.
    ui.frame();
    assert!(ui.screen().log.is_empty(), "{:?}", ui.screen().log);
    // A replaced text starts its history afresh: nothing to undo.
    ui.type_text("code", "x").unwrap();
    ui.key("Mod+Z").unwrap();
    ui.key("Mod+Z").unwrap();
    assert_eq!(shown(&mut ui), "fn reset() {}\n");
}

#[test]
fn the_diff_follows_both_texts() {
    let mut ui = source();
    assert_eq!(diff_rows(&mut ui), 0, "nothing changed yet");
    ui.type_text("code", "// end").unwrap();
    // A heading, one line of context, and the added last line.
    assert_eq!(diff_rows(&mut ui), 3);
    ui.press("bar/save").unwrap();
    assert_eq!(diff_rows(&mut ui), 0);
    assert!(
        ui.tree().contains("Diff \"Changes\" context=1"),
        "{}",
        ui.tree()
    );
}

#[test]
fn alt_arrows_move_between_changes() {
    let before: String = (1..=60).map(|n| format!("line {n}\n")).collect();
    let after = before
        .replace("line 5\n", "five\n")
        .replace("line 50\n", "fifty\n");
    let screen = Source {
        saved: before,
        text: after,
        log: Vec::new(),
        editing: false,
    };
    let mut ui = Harness::build(screen, (600.0, 300.0), |_| {});
    ui.frame();
    let root = rndr_kit::entity::<Source>(ui.app().world(), "diff").unwrap();
    let handle = DiffHandle { root };
    rndr_core::request_focus(ui.app().world_mut(), root);
    ui.frame();
    ui.key("Alt+Down").unwrap();
    let first = handle.focused_hunk(ui.app().world());
    ui.key("Alt+Down").unwrap();
    let second = handle.focused_hunk(ui.app().world());
    assert!(
        first.is_some() && second.is_some() && first != second,
        "{first:?} {second:?}"
    );
    ui.key("Alt+Up").unwrap();
    assert_eq!(handle.focused_hunk(ui.app().world()), first);
}

#[test]
fn an_editor_that_leaves_closes_its_document() {
    let mut ui = source();
    let open = |ui: &mut Harness<Source>| {
        world(ui)
            .resource::<SourceDocuments>()
            .map_or(0, |docs| docs.ids().count())
    };
    assert_eq!(open(&mut ui), 1);
    ui.press("bar/close").unwrap();
    assert_eq!(open(&mut ui), 0);
    assert!(rndr_kit::entity::<Source>(world(&mut ui), "code").is_none());
}

#[test]
fn text_that_grows_does_not_scroll_an_editor() {
    let mut ui = source();
    let offset = |ui: &mut Harness<Source>| {
        let editor = rndr_kit::entity::<Source>(world(ui), "code").unwrap();
        let editor = world(ui).get::<rndr_core::Editor>(editor).unwrap();
        editor.offset
    };
    for lines in 1..40 {
        rndr_kit::update(ui.app().world_mut(), |s: &mut Source| {
            s.text = "a line\n".repeat(lines);
        });
        ui.frame();
        assert_eq!(offset(&mut ui), 0.0, "with {lines} lines");
    }
}
