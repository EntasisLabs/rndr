//! Files dragged in from the desktop onto `DropZone`s.

use std::path::PathBuf;

use rndr_core::{BorderSides, FileDrop};
use rndr_kit::{view, Cx, Harness, UiConsumer, View};

/// A page that takes any file, with a smaller zone for images inside it.
#[derive(Default)]
struct Desk {
    got: Vec<String>,
}

#[derive(Clone)]
enum Act {
    Page(Vec<PathBuf>),
    Images(Vec<PathBuf>),
    Over(bool),
}

impl UiConsumer for Desk {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        DropZone {
            on_drop: Page,
            padding: 40,
            height: 300,
            title: Text("Anything"),
            images: DropZone {
                accepts: ["png", "jpg"],
                on_drop: Images,
                on_hover: Over,
                height: 120,
                hint: Text("Images"),
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        let names = |paths: Vec<PathBuf>| {
            let names: Vec<_> = paths.iter().map(|p| p.display().to_string()).collect();
            names.join(" ")
        };
        self.got.push(match action {
            Act::Page(paths) => format!("page {}", names(paths)),
            Act::Images(paths) => format!("images {}", names(paths)),
            Act::Over(over) => format!("over {over}"),
        });
    }
}

fn desk() -> Harness<Desk> {
    let mut ui = Harness::build(Desk::default(), (400.0, 400.0), |_| {});
    ui.frame();
    ui
}

fn edged(ui: &mut Harness<Desk>, path: &str) -> bool {
    let world = ui.app().world();
    let entity = rndr_kit::entity::<Desk>(world, path).unwrap();
    world.has::<BorderSides>(entity)
}

#[test]
fn files_go_to_the_smallest_zone_that_takes_them() {
    let mut ui = desk();
    ui.drop_files("images", &["cat.PNG", "notes.txt", "dog.jpg"])
        .unwrap();
    // The image zone takes the images, in order; the page takes the rest.
    assert_eq!(
        ui.screen().got,
        [
            "over true",
            "over false",
            "images cat.PNG dog.jpg",
            "page notes.txt"
        ]
    );
    ui.drop_files("title", &["a.png"]).unwrap();
    assert_eq!(ui.screen().got.last().unwrap(), "page a.png");
}

#[test]
fn hovering_files_edge_the_zone_until_they_leave() {
    let mut ui = desk();
    ui.hover_files("images", &["cat.png"]).unwrap();
    assert!(edged(&mut ui, "images"));
    assert!(!edged(&mut ui, ""), "only the zone they would land in");
    assert_eq!(ui.screen().got, ["over true"]);

    // Text over the image zone would land on the page, so the page shows it.
    ui.leave_files();
    assert!(!edged(&mut ui, "images"));
    ui.hover_files("images", &["notes.txt"]).unwrap();
    assert!(edged(&mut ui, ""));
    assert!(!edged(&mut ui, "images"));
    ui.leave_files();
    assert!(!edged(&mut ui, ""));
    assert_eq!(ui.screen().got, ["over true", "over false"]);
}

#[derive(Default)]
struct One {
    got: Vec<PathBuf>,
}

impl UiConsumer for One {
    type Action = Vec<PathBuf>;

    #[view]
    fn view(&self) -> View<Vec<PathBuf>> {
        Column {
            zone: DropZone {
                on_drop: |paths| paths,
                hint: Text("Drop"),
            },
        }
    }

    fn handle(&mut self, paths: Vec<PathBuf>, _: &mut Cx<Self>) {
        self.got.extend(paths);
    }
}

#[test]
fn without_a_point_the_only_zone_takes_the_drop() {
    let mut ui = Harness::build(One::default(), (300.0, 200.0), |_| {});
    ui.frame();
    let drop = FileDrop::from_report("a.txt", None);
    rndr_core::send(ui.app().world_mut(), drop);
    ui.frame();
    assert_eq!(ui.screen().got, [PathBuf::from("a.txt")]);

    // Two zones: no point says which, so neither gets it.
    let mut ui = desk();
    let drop = FileDrop::from_report("a.txt", None);
    rndr_core::send(ui.app().world_mut(), drop);
    ui.frame();
    assert!(ui.screen().got.is_empty());
}

#[test]
fn scripts_hover_and_drop_files() {
    let mut ui = desk();
    ui.run("hover images cat.png\nhover off\ndrop images a.jpg b.md")
        .unwrap();
    assert_eq!(
        ui.screen().got,
        [
            "over true",
            "over false",
            "over true",
            "over false",
            "images a.jpg",
            "page b.md"
        ]
    );
    let error = ui.run("drop images").unwrap_err();
    assert!(error.message.contains("drop PATH FILE"), "{error:?}");
    let outline = ui.tree();
    assert!(outline.contains("DropZone"), "{outline}");
    assert!(outline.contains(r#"accepts=["png", "jpg"]"#), "{outline}");
}
