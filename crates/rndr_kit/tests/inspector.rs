//! `Inspector`: properties edited as drafts and committed.

use rndr_kit::{view, Cx, Harness, UiConsumer, View};

#[derive(Clone, Debug, PartialEq)]
struct Shape {
    id: u32,
    title: String,
    width: f64,
    visible: bool,
    align: char,
}

struct Edit {
    shapes: Vec<Shape>,
    shown: usize,
    log: Vec<String>,
    locked: bool,
}

#[derive(Clone)]
enum Act {
    Title(String),
    Width(f64),
    Visible(bool),
    Align(char),
    Next,
}

impl UiConsumer for Edit {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        let shape = &self.shapes[self.shown];
        Column {
            height: Fill,
            next: Button("Next shape", on_press = Next),
            jump: Shortcut("Mod+J", on_press = Next),
            props: Inspector {
                label: "Shape",
                object: shape.id,
                general: Group {
                    label: "General",
                    title: TextProperty(
                        "Title",
                        value = &shape.title,
                        max = 12,
                        readonly = self.locked,
                        on_commit = Title,
                    ),
                    visible: BoolProperty("Visible", checked = shape.visible, on_commit = Visible),
                },
                width: NumberProperty(
                    "Width",
                    value = shape.width,
                    min = 0,
                    max = 500,
                    description = "In points",
                    on_commit = Width,
                ),
                align: ChoiceProperty(
                    "Align",
                    options = [('s', "Start"), ('c', "Center"), ('e', "End")],
                    selected = shape.align,
                    on_commit = Align,
                ),
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        let shape = &mut self.shapes[self.shown];
        let line = match action {
            Act::Title(t) => {
                shape.title = t.clone();
                format!("title {t}")
            }
            Act::Width(w) => {
                shape.width = w;
                format!("width {w}")
            }
            Act::Visible(v) => {
                shape.visible = v;
                format!("visible {v}")
            }
            Act::Align(a) => {
                shape.align = a;
                format!("align {a}")
            }
            Act::Next => {
                self.shown = (self.shown + 1) % self.shapes.len();
                return;
            }
        };
        self.log.push(line);
    }
}

fn shape(id: u32, title: &str) -> Shape {
    Shape {
        id,
        title: title.into(),
        width: 40.0,
        visible: true,
        align: 's',
    }
}

fn edit() -> Harness<Edit> {
    let screen = Edit {
        shapes: vec![shape(1, "Box"), shape(2, "Circle")],
        shown: 0,
        log: Vec::new(),
        locked: false,
    };
    let mut ui = Harness::build(screen, (480.0, 800.0), |_| {});
    ui.frame();
    ui
}

#[test]
fn enter_commits_a_typed_draft() {
    let mut ui = edit();
    ui.type_text("props/general/title", "es").unwrap();
    assert!(ui.screen().log.is_empty(), "typing is only a draft");
    ui.key("enter").unwrap();
    assert_eq!(ui.screen().log, ["title Boxes"]);
    assert_eq!(ui.screen().shapes[0].title, "Boxes");
}

#[test]
fn numbers_commit_by_their_button_and_escape_cancels() {
    let mut ui = edit();
    ui.type_text("props/width", "5").unwrap();
    ui.press("props/width/commit").unwrap();
    assert_eq!(ui.screen().log, ["width 405"]);
    // Out of range: no commit.
    ui.type_text("props/width", "0").unwrap();
    ui.key("enter").unwrap();
    assert_eq!(ui.screen().log.len(), 1, "{:?}", ui.screen().log);
    ui.key("escape").unwrap();
    assert_eq!(ui.screen().shapes[0].width, 405.0);
}

#[test]
fn toggles_and_choices_commit_their_drafts() {
    let mut ui = edit();
    ui.press("props/general/visible").unwrap();
    assert!(ui.screen().log.is_empty(), "a toggle is a draft too");
    ui.press("props/general/visible/commit").unwrap();
    assert_eq!(ui.screen().log, ["visible false"]);
    ui.choose("props/align", "End").unwrap();
    ui.press("props/align/commit").unwrap();
    assert_eq!(ui.screen().log.last().unwrap(), "align e");
}

#[test]
fn another_object_drops_the_draft() {
    let mut ui = edit();
    ui.type_text("props/general/title", "!!").unwrap();
    ui.press("next").unwrap();
    assert!(ui.screen().log.is_empty(), "{:?}", ui.screen().log);
    // The field shows the new object's title, not the old draft.
    let world = ui.app().world();
    let field = rndr_kit::entity::<Edit>(world, "props/general/title").unwrap();
    let text = &world.get::<rndr_core::Label>(field).unwrap().text;
    assert_eq!(text, "Circle");
    assert!(
        ui.tree().contains("Inspector \"Shape\" object=2"),
        "{}",
        ui.tree()
    );
    assert!(
        ui.tree()
            .contains("TextProperty \"Title\" value=\"Circle\" max=12 [on_commit]"),
        "{}",
        ui.tree()
    );
}

#[test]
fn a_draft_is_not_committed_to_another_object() {
    let mut ui = edit();
    ui.press("props/general/visible").unwrap();
    // The selection changes while the draft still has focus.
    ui.key("Mod+J").unwrap();
    assert_eq!(ui.screen().shown, 1);
    // The draft went with the old object: there is nothing to commit.
    let _ = ui.press("props/general/visible/commit");
    assert!(ui.screen().log.is_empty(), "{:?}", ui.screen().log);
    assert!(ui.screen().shapes[1].visible);
}

#[test]
fn a_readonly_property_sends_nothing() {
    let mut ui = Harness::build(
        Edit {
            shapes: vec![shape(1, "Box")],
            shown: 0,
            log: Vec::new(),
            locked: true,
        },
        (480.0, 800.0),
        |_| {},
    );
    ui.frame();
    let _ = ui.type_text("props/general/title", "x");
    ui.key("enter").unwrap();
    assert!(ui.screen().log.is_empty());
}
