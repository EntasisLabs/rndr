//! Documents in a `Workspace`: tabs that open, show, close, and split into
//! panes the kit keeps.

use rndr_core::{Hidden, Rect, World};
use rndr_kit::{view, Cx, Harness, Side, UiConsumer, View};

/// An editor whose open files are the app's, and whose panes are the kit's.
struct Editor {
    files: Vec<(u32, &'static str)>,
    shown: Option<u32>,
    log: Vec<String>,
    /// Bumped by `touch`, to sync without changing the documents.
    touched: u32,
}

#[derive(Clone)]
enum Act {
    Show(u32),
    Close(u32),
    Open,
    First,
    Touch,
}

const NAMES: [&str; 5] = ["main.rs", "lib.rs", "notes.md", "todo.txt", "build.rs"];

impl UiConsumer for Editor {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            height: Fill,
            bar: Row {
                open: Button("Open", on_press = Open),
                first: Button("First", on_press = First),
                touch: Button("Touch {self.touched}", on_press = Touch),
            },
            docs: Workspace {
                label: "Files",
                selected: self.shown,
                on_select: Show,
                on_close: Close,
                rows: for (id, name) in &self.files {
                    Document {
                        key: *id,
                        label: *name,
                        dirty: *id == 2,
                        padding: 8,
                        body: Text("Body of {name}"),
                    }
                },
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Show(id) => {
                self.log.push(format!("show {id}"));
                self.shown = Some(id);
            }
            Act::Close(id) => {
                self.log.push(format!("close {id}"));
                self.files.retain(|(f, _)| *f != id);
            }
            Act::Open => {
                let id = self.files.iter().map(|(f, _)| *f).max().unwrap_or(0) + 1;
                self.files
                    .push((id, NAMES[(id as usize - 1) % NAMES.len()]));
            }
            Act::First => self.shown = self.files.first().map(|(f, _)| *f),
            Act::Touch => self.touched += 1,
        }
    }
}

fn editor(open: usize) -> Harness<Editor> {
    let files = (1..=open as u32)
        .map(|id| (id, NAMES[id as usize - 1]))
        .collect();
    let screen = Editor {
        files,
        shown: None,
        log: Vec::new(),
        touched: 0,
    };
    let mut ui = Harness::build(screen, (900.0, 500.0), |_| {});
    ui.frame();
    ui.frame();
    ui
}

fn world(ui: &mut Harness<Editor>) -> &World {
    ui.app().world()
}

fn rect(ui: &mut Harness<Editor>, path: &str) -> Rect {
    let entity = rndr_kit::entity::<Editor>(world(ui), path).unwrap_or_else(|| panic!("{path}"));
    world(ui).get::<Rect>(entity).copied().unwrap_or_default()
}

/// Whether the content at `path` is on screen: nothing above it is hidden.
fn showing(ui: &mut Harness<Editor>, path: &str) -> bool {
    let Some(mut at) = rndr_kit::entity::<Editor>(world(ui), path) else {
        return false;
    };
    let world = world(ui);
    loop {
        if world.has::<Hidden>(at) {
            return false;
        }
        match world.get::<rndr_core::Parent>(at) {
            Some(parent) => at = parent.entity,
            None => return true,
        }
    }
}

/// Each tab's x, in order along the bar, by document.
fn tab_order(ui: &mut Harness<Editor>) -> Vec<u32> {
    let ids: Vec<u32> = ui.screen().files.iter().map(|(id, _)| *id).collect();
    let mut at: Vec<(f32, u32)> = ids
        .into_iter()
        .map(|id| (rect(ui, &format!("docs/rows/{id}")).x, id))
        .collect();
    at.sort_by(|a, b| a.0.total_cmp(&b.0));
    at.into_iter().map(|(_, id)| id).collect()
}

#[test]
fn documents_open_as_tabs_and_a_new_one_opens_beside_the_shown_one() {
    let mut ui = editor(3);
    assert!(ui.tree().contains("Workspace \"Files\""), "{}", ui.tree());
    assert_eq!(tab_order(&mut ui), [1, 2, 3]);
    // The first document opened is the one shown.
    assert!(showing(&mut ui, "docs/rows/1/body"));
    assert!(!showing(&mut ui, "docs/rows/2/body"));

    ui.press("docs/rows/2").unwrap();
    assert_eq!(ui.screen().log, ["show 2"]);
    assert!(showing(&mut ui, "docs/rows/2/body"));
    assert!(!showing(&mut ui, "docs/rows/1/body"));

    // Opened beside the one shown, and shown.
    ui.press("bar/open").unwrap();
    assert_eq!(tab_order(&mut ui), [1, 2, 4, 3]);
    assert!(showing(&mut ui, "docs/rows/4/body"));
    assert!(!showing(&mut ui, "docs/rows/2/body"));
}

#[test]
fn the_apps_selected_is_followed_when_it_changes() {
    let mut ui = editor(3);
    ui.press("docs/rows/3").unwrap();
    assert!(showing(&mut ui, "docs/rows/3/body"));
    // A sync that leaves `selected` alone keeps the user's choice.
    ui.press("bar/touch").unwrap();
    assert!(showing(&mut ui, "docs/rows/3/body"));
    // A new `selected` is shown.
    ui.press("bar/first").unwrap();
    assert!(showing(&mut ui, "docs/rows/1/body"));
    assert!(!showing(&mut ui, "docs/rows/3/body"));
}

#[test]
fn closing_asks_the_app_and_a_document_left_out_closes() {
    let mut ui = editor(3);
    ui.press("docs/rows/2").unwrap();
    ui.key("Mod+W").unwrap();
    // The app closed it by leaving it out.
    assert_eq!(ui.screen().log, ["show 2", "close 2"]);
    assert!(rndr_kit::entity::<Editor>(world(&mut ui), "docs/rows/2").is_none());
    assert_eq!(tab_order(&mut ui), [1, 3]);
    // A neighbour is shown in its place.
    let shown = ["docs/rows/1/body", "docs/rows/3/body"]
        .iter()
        .filter(|path| showing(&mut ui, path))
        .count();
    assert_eq!(shown, 1);
}

#[test]
fn dragging_a_tab_to_an_edge_splits_and_the_layout_holds() {
    let mut ui = editor(3);
    let before = rndr_kit::entity::<Editor>(world(&mut ui), "docs/rows/2/body").unwrap();
    ui.split("docs/rows/2", Side::Right, "docs/rows/1").unwrap();
    // Two panes side by side, each showing a document.
    let (one, two) = (rect(&mut ui, "docs/rows/1"), rect(&mut ui, "docs/rows/2"));
    assert!(two.x > 400.0, "lib.rs moved to the right half: {two:?}");
    assert!(one.x < 400.0, "main.rs stayed left: {one:?}");
    assert!(showing(&mut ui, "docs/rows/2/body"));
    assert!(showing(&mut ui, "docs/rows/1/body") || showing(&mut ui, "docs/rows/3/body"));
    // The moved document kept its content.
    let after = rndr_kit::entity::<Editor>(world(&mut ui), "docs/rows/2/body").unwrap();
    assert_eq!(before, after);

    // A sync the layout plays no part in keeps it.
    ui.press("bar/touch").unwrap();
    assert!(rect(&mut ui, "docs/rows/2").x > 400.0);
    // Focus in the right pane makes it the one in use, and shows lib.rs.
    ui.press("docs/rows/2").unwrap();
    assert_eq!(ui.screen().log, ["show 2"]);
    // A document opened goes in the pane in use.
    ui.press("bar/open").unwrap();
    assert!(rect(&mut ui, "docs/rows/4").x > 400.0);
    // Closing the right pane's documents folds it away.
    ui.press("docs/rows/4").unwrap();
    ui.key("Mod+W").unwrap();
    ui.press("docs/rows/2").unwrap();
    ui.key("Mod+W").unwrap();
    assert!(rect(&mut ui, "docs/rows/3").x < 400.0);
    let body = rect(&mut ui, "docs/rows/1/body");
    assert!(
        body.w > 800.0,
        "one pane fills the workspace again: {body:?}"
    );
}

#[test]
fn with_nothing_open_it_shows_nothing_until_a_document_opens() {
    let mut ui = editor(1);
    ui.press("docs/rows/1").unwrap();
    ui.key("Mod+W").unwrap();
    assert!(ui.screen().files.is_empty());
    assert!(!ui.tree().contains("Document"));
    ui.press("bar/open").unwrap();
    assert!(showing(&mut ui, "docs/rows/1/body"));
}

/// Tabs that the app gives no way to close.
struct Viewer;

impl UiConsumer for Viewer {
    type Action = ();

    #[view]
    fn view(&self) -> View<()> {
        Workspace {
            readme: Document {
                label: "README",
                text: Text("Read me"),
            },
            license: Document {
                label: "LICENSE",
                icon: File,
                text: Text("MIT"),
            },
        }
    }

    fn handle(&mut self, _: (), _: &mut Cx<Self>) {}
}

#[test]
fn named_documents_and_no_close_without_on_close() {
    let mut ui = Harness::build(Viewer, (600.0, 400.0), |_| {});
    ui.frame();
    let tree = ui.tree();
    assert!(
        tree.contains("license: Document \"LICENSE\" icon=File"),
        "{tree}"
    );
    ui.press("license").unwrap();
    ui.key("Mod+W").unwrap();
    ui.frame();
    assert!(rndr_kit::entity::<Viewer>(ui.app().world(), "license").is_some());
}

#[test]
fn scripts_split_documents() {
    let mut ui = editor(2);
    ui.run("drag docs/rows/2 below docs/rows/1").unwrap();
    assert!(rect(&mut ui, "docs/rows/2").y > 250.0);
    let err = ui.run("drag docs/rows/1 sideways docs/rows/2").unwrap_err();
    assert!(err.to_string().contains("left|right|above|below"), "{err}");
    let err = ui.run("drag bar/open left docs/rows/2").unwrap_err();
    assert!(err.to_string().contains("not a document"), "{err}");
}

#[test]
fn a_layout_change_the_app_never_hears_about_holds() {
    // No `on_select`: reordering by keyboard sends nothing, and the kit
    // draws the new order itself.
    let mut ui = Harness::build(Viewer, (600.0, 400.0), |_| {});
    ui.frame();
    let x = |ui: &mut Harness<Viewer>, path: &str| {
        let entity = rndr_kit::entity::<Viewer>(ui.app().world(), path).unwrap();
        ui.app().world().get::<Rect>(entity).unwrap().x
    };
    assert!(x(&mut ui, "readme") < x(&mut ui, "license"));
    ui.press("readme").unwrap();
    ui.key("Alt+Right").unwrap();
    ui.frame();
    assert!(
        x(&mut ui, "readme") > x(&mut ui, "license"),
        "{}",
        ui.tree()
    );
}
