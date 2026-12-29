//! Making a HUD in the studio, as a person would without a window.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use rndr_core::TextEngine;
use rndr_kit::Harness;
use rndr_motion_ui::{Editor, HudDesign};
use rndr_render::ParleyText;
use serde_json::Value;

type Ui = Harness<Editor>;

const STAGE: &str = "middle/center/stage";
/// Where the hits in a row are over the stage, in the HUD for fights.
const COMBO: &str = "73,333";

fn open(editor: Editor) -> Ui {
    let mut ui = Harness::build(editor, (1240.0, 780.0), |world| {
        let engine: Arc<dyn TextEngine> = Arc::new(ParleyText::bundled());
        world.insert_resource(engine);
    });
    rndr_motion_ui::install(ui.app());
    ui.frame();
    paint(&mut ui);
    ui
}

/// Where parts are is known once they were painted.
fn paint(ui: &mut Ui) {
    rndr_paint::frame(ui.app());
}

fn run(ui: &mut Ui, script: &str) {
    for line in script
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        if let Err(trouble) = ui.run(line) {
            panic!("{line}: {trouble}");
        }
        paint(ui);
    }
}

/// A place for files that is only for one test.
struct Place(PathBuf);

impl Place {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let next = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("rndr hud maker {} {next}", std::process::id());
        let place = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&place).unwrap();
        Self(place)
    }

    /// The HUD for fights, in a file.
    fn fight(&self) -> PathBuf {
        let file = self.0.join("fight.hud.json");
        std::fs::copy("huds/fight.hud.json", &file).unwrap();
        file
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn read(file: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
}

fn part(file: &Path, name: &str) -> Value {
    let parts = read(file)["parts"].as_array().unwrap().clone();
    let found = parts.into_iter().find(|part| part["part"] == name);
    found.unwrap_or_else(|| panic!("there is no {name}"))
}

#[test]
fn a_part_goes_where_it_is_dragged_and_back_in_line_when_it_is_near() {
    let place = Place::new();
    let file = place.fight();
    let mut ui = open(Editor::open(&file).unwrap());
    let before = part(&file, "combo");
    run(
        &mut ui,
        &format!("drag {STAGE} {COMBO} 200,300 330,250\nkey mod+s"),
    );
    let moved = part(&file, "combo");
    assert_eq!(moved["at"], "top");
    assert!(moved["off"].is_array(), "{moved}");

    // Back to about where it was, which is in line at the left.
    run(
        &mut ui,
        &format!("drag {STAGE} 330,250 200,300 78,338\nkey mod+s"),
    );
    assert_eq!(part(&file, "combo"), before);

    run(&mut ui, "key mod+z\nkey mod+s");
    assert_eq!(part(&file, "combo"), moved, "a drag is one step");
    run(&mut ui, "key mod+z\nkey mod+s");
    assert_eq!(part(&file, "combo"), before);
}

#[test]
fn a_part_is_made_larger_at_its_corner_or_with_the_slider() {
    let place = Place::new();
    let file = place.fight();
    let mut ui = open(Editor::open(&file).unwrap());
    run(&mut ui, &format!("drag {STAGE} {COMBO} 74,333"));
    run(
        &mut ui,
        &format!("drag {STAGE} 164,369 230,385 298,402\nkey mod+s"),
    );
    let larger = part(&file, "combo");
    let size = larger["size"].as_f64().unwrap_or_default();
    assert!((1.7..2.3).contains(&size), "{larger}");
    assert_eq!(larger["at"], "left");
    run(
        &mut ui,
        "key mod+z\nset middle/options/all/part/3/all/place/size 2",
    );
    run(&mut ui, "key mod+s");
    assert_eq!(part(&file, "combo")["size"], 2.0);
    run(&mut ui, "key mod+z\nkey mod+s");
    assert_eq!(part(&file, "combo").get("size"), None);
}

#[test]
fn everything_can_be_added_shown_and_taken_out_again() {
    let mut ui = open(Editor::default());
    run(
        &mut ui,
        "press toolbar/right/hud\nchoose middle/side/tabs/pick Add",
    );
    let tree = ui.tree();
    let all: Vec<&str> = tree
        .lines()
        .filter_map(|line| line.trim().strip_prefix("add: Button \""))
        .filter_map(|line| line.split('"').next())
        .collect();
    assert_eq!(all.len(), 28, "{all:?}");
    for name in all {
        ui.press(&find(&tree, name)).unwrap();
        for tab in ["Look", "Values", "Part"] {
            ui.choose("middle/options/tabs/pick", tab).unwrap();
        }
        ui.run("key mod+d\nkey delete\nkey mod+z").unwrap();
    }
    paint(&mut ui);
    run(&mut ui, "press bar/right/done");
    let text = ui.screen().document().hud().unwrap().to_string();
    let design = HudDesign::from_json(&text).unwrap();
    assert_eq!(design.to_json(), text);
    let parts: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(parts["parts"].as_array().unwrap().len(), 2 * 28);
}

/// The path of the button to add what is called `name`.
fn find(tree: &str, name: &str) -> String {
    let mut path: Vec<(usize, String)> = Vec::new();
    for line in tree.lines() {
        let deep = line.len() - line.trim_start().len();
        path.retain(|(other, _)| *other < deep);
        let line = line.trim();
        let field = match line.strip_prefix('[') {
            Some(line) => line.split(']').next(),
            None => line.split(':').next(),
        };
        // The outermost one has no name.
        if deep == 0 && !line.contains(": ") {
            continue;
        }
        path.push((deep, field.unwrap_or_default().to_owned()));
        if line.starts_with(&format!("add: Button {name:?}")) {
            let path: Vec<String> = path.into_iter().map(|(_, field)| field).collect();
            return path.join("/");
        }
    }
    panic!("there is no {name}");
}

#[test]
fn the_hud_of_a_scene_is_part_of_it() {
    let mut ui = open(Editor::default());
    run(&mut ui, "press toolbar/right/hud");
    // There is nothing in it, so there is one to start from.
    run(&mut ui, "press middle/side/all/start/ready/Race/begin");
    run(&mut ui, "press bar/right/done");
    assert!(ui.screen().document().hud().is_some());
    run(&mut ui, "key mod+z");
    assert!(ui.screen().document().hud().is_none());
}

#[test]
fn a_file_dropped_on_a_scene_becomes_the_hud_of_it() {
    let place = Place::new();
    let mut ui = open(Editor::default());
    let file = place.fight();
    let path = file.to_str().unwrap();
    ui.drop_files("middle/center/viewport", &[path]).unwrap();
    paint(&mut ui);
    run(
        &mut ui,
        "expect bar/message/note \"The HUD of\"\npress bar/right/done",
    );
    let kept = ui.screen().document().hud().unwrap().to_string();
    let from_file = HudDesign::open(&file).unwrap();
    assert!(HudDesign::from_json(&kept).unwrap() == from_file);
}

#[test]
fn what_was_changed_is_not_thrown_away_without_asking() {
    let mut ui = open(Editor::default());
    run(
        &mut ui,
        "press toolbar/right/hud
        press middle/side/all/start/ready/Farm/begin
        press bar/leave
        press leaving/stay
        gone leaving
        press bar/leave
        press leaving/leave
        gone middle/side/tabs",
    );
    assert!(ui.screen().document().hud().is_none());
}

#[test]
fn a_new_one_asks_for_a_file_and_a_wrong_one_is_not_kept() {
    let place = Place::new();
    let mut ui = open(Editor::welcome());
    run(
        &mut ui,
        "press cards/row/0/card/Game HUD/begin
        choose middle/side/tabs/pick Add",
    );
    let count = find(&ui.tree(), "Count");
    run(&mut ui, &format!("press {count}"));
    let value = "middle/options/all/part/0/all/show/when";
    run(&mut ui, &format!("type {value} {{coins\nkey mod+s"));
    run(
        &mut ui,
        "expect bar/message/note \"Something in Count isn't right yet\"",
    );
    run(
        &mut ui,
        &format!("type {value} }} > 3\npress bar/right/done"),
    );
    let file = place.0.join("mine");
    ui.choose_file(Some(&file)).unwrap();
    ui.frame();
    let saved = place.0.join("mine.hud.json");
    assert_eq!(part(&saved, "count")["show"], "{coins} > 3");
}

#[test]
fn what_someone_else_does_to_the_file_shows_unless_it_would_undo_something() {
    let place = Place::new();
    let file = place.fight();
    let mut ui = open(Editor::open(&file).unwrap());
    let write = |look: &str| {
        let mut all = read(&file);
        all["look"] = look.into();
        std::fs::write(&file, all.to_string()).unwrap();
    };
    write("cozy");
    run(
        &mut ui,
        "wait 1200\nexpect bar/message/note \"Someone changed the file\"",
    );
    run(&mut ui, "key mod+s");
    assert_eq!(read(&file)["look"], "cozy");

    run(
        &mut ui,
        "press middle/options/all/look/bases/rows/0/base/clean/pick",
    );
    write("visor");
    run(
        &mut ui,
        "wait 1200\nexpect bar/message/note \"Someone changed the file\"",
    );
    run(&mut ui, "key mod+s");
    assert_eq!(read(&file)["look"], "clean");
}

#[test]
fn it_can_be_played_and_values_can_be_tried() {
    let place = Place::new();
    let file = place.fight();
    let mut ui = open(Editor::open(&file).unwrap());
    run(
        &mut ui,
        "choose middle/options/tabs/pick Values
        type middle/options/all/values/value/combo/one/head/rest/words 33
        press bar/right/play
        wait 300
        gone middle/side
        key escape
        expect middle/side
        key mod+s",
    );
    assert_eq!(read(&file)["try"]["combo"], 1433);
}
