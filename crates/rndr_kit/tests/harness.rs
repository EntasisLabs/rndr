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

#[derive(Default)]
struct Sketch {
    wide: bool,
    events: Vec<(rndr_kit::PointerKind, [f32; 2])>,
}

#[derive(Clone)]
enum SketchAct {
    Pointer(rndr_kit::PointerEvent),
    Hide,
}

impl UiConsumer for Sketch {
    type Action = SketchAct;

    #[view]
    fn view(&self) -> View<SketchAct> {
        let count = self.events.len();
        Column {
            padding: 10,
            hide: Button("Hide", on_press = Hide),
            pad: if !self.wide {
                Canvas(
                    "Pad",
                    height = 80,
                    draw = move |_, canvas, size| {
                        let side = [size[0].min(count as f32), 1.0];
                        canvas.fill(
                            rndr_paint::Path::polygon(&[[0.0; 2], [side[0], 0.0], side]),
                            rndr_core::Color::WHITE,
                            rndr_paint::FillRule::NonZero,
                        );
                    },
                    on_pointer = Pointer,
                )
            },
        }
    }

    fn handle(&mut self, action: SketchAct) {
        match action {
            SketchAct::Pointer(event) => self.events.push((event.kind, event.at)),
            SketchAct::Hide => self.wide = true,
        }
    }
}

#[test]
fn a_canvas_reports_a_drag_in_its_own_points_and_draws() {
    use rndr_kit::PointerKind::{Drag, Press, Release};
    let mut ui = Harness::build(Sketch::default(), (320.0, 240.0), |_| {});
    ui.run("drag pad 5,6 40,20 400,300").unwrap();
    assert_eq!(
        ui.screen().events,
        [
            (Press, [5.0, 6.0]),
            (Drag, [40.0, 20.0]),
            (Drag, [400.0, 300.0]),
            (Release, [400.0, 300.0]),
        ],
        "a drag keeps reporting after it leaves"
    );
    ui.drag("pad", &[[5.0, 6.0]]).unwrap();
    let input = ui.app().world_mut().resource_mut::<rndr_core::Input>();
    input.unwrap().scroll = [0.0, -32.0];
    ui.frame();
    assert_eq!(
        ui.screen().events.last(),
        Some(&(rndr_kit::PointerKind::Scroll([0.0, -32.0]), [5.0, 6.0]))
    );
    let fills = |ui: &mut Harness<Sketch>| {
        let frame = rndr_paint::frame(ui.app());
        let fill = |d: &&rndr_paint::Placed| matches!(d.op, rndr_paint::Op::Path(_));
        frame.draws.iter().filter(fill).count()
    };
    assert_eq!(fills(&mut ui), 1);
    ui.run("press hide\nwait 1000\ngone pad").unwrap();
    assert_eq!(fills(&mut ui), 0);
    let error = ui.run("drag hide 1,1").unwrap_err().message;
    assert_eq!(error, "`hide` is not a canvas");
}

struct Panel {
    first: bool,
}

#[derive(Clone)]
struct Swap;

impl UiConsumer for Panel {
    type Action = Swap;

    #[view]
    fn view(&self) -> View<Swap> {
        Column {
            swap: Button("Swap", on_press = Swap),
            panel: Column {
                instant: true,
                one: if self.first {
                    Column { text: Text("One") }
                },
                two: if !self.first {
                    Column { text: Text("Two") }
                },
            },
        }
    }

    fn handle(&mut self, _: Swap) {
        self.first = !self.first;
    }
}

#[test]
fn an_instant_panel_swaps_without_holding_the_old_place() {
    let mut ui = Harness::build(Panel { first: true }, (320.0, 240.0), |_| {});
    let place = |ui: &mut Harness<Panel>, name: &str| {
        let tree = ui.tree();
        let line = tree.lines().find(|l| l.contains(name)).unwrap().to_owned();
        line.split_once('@').unwrap().1.to_owned()
    };
    let one = place(&mut ui, "\"One\"");
    ui.press("swap").unwrap();
    assert_eq!(place(&mut ui, "\"Two\""), one);
}

struct Long(usize);

impl UiConsumer for Long {
    type Action = Swap;

    #[view]
    fn view(&self) -> View<Swap> {
        Column {
            list: Column {
                height: 100,
                scroll: true,
                row: for row in 0..self.0 {
                    Row {
                        key: row,
                        height: 20,
                        name: Button("Add", on_press = Swap),
                    }
                },
            },
        }
    }

    fn handle(&mut self, _: Swap) {
        self.0 += 1;
    }
}

#[test]
fn a_scrolling_column_keeps_its_place_when_the_view_changes() {
    let mut ui = Harness::build(Long(10), (320.0, 240.0), |_| {});
    let top = |ui: &mut Harness<Long>, path: &str| {
        let tree = ui.tree();
        let line = tree.lines().find(|l| l.trim().starts_with(path)).unwrap();
        let at = line.split_once('@').unwrap().1;
        at.split([',', ' ']).nth(1).unwrap().parse::<f32>().unwrap()
    };
    let wheel = |ui: &mut Harness<Long>, y: f32| {
        let input = ui.app().world_mut().resource_mut::<rndr_core::Input>();
        let input = input.unwrap();
        input.pointer.position = [50.0, 50.0];
        input.scroll = [0.0, y];
        ui.frame();
        ui.wait(500);
    };
    let start = top(&mut ui, "[0] Row");
    wheel(&mut ui, -60.0);
    assert_eq!(top(&mut ui, "[0] Row"), start - 60.0);
    ui.press("list/row/5/name").unwrap();
    ui.wait(500);
    assert_eq!(top(&mut ui, "[0] Row"), start - 60.0);
    // Eleven rows now, and room for five.
    wheel(&mut ui, -1000.0);
    assert_eq!(top(&mut ui, "[0] Row"), start - 120.0);
}
