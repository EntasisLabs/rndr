//! Designing something for a 3D printer, from the bed to the file.

use rndr_core::{FileDialogKind, Rect};
use rndr_kit::Harness;
use rndr_motion::glam::Vec3;
use rndr_motion::{Object, View};
use rndr_motion_ui::Editor;

type Ui = Harness<Editor>;

const VIEW: &str = "middle/center/viewport";
const LIBRARY: &str = "middle/scene/library/all";
const PANEL: &str = "middle/inspector";

fn begin() -> Ui {
    let mut ui = Harness::build(Editor::welcome(), (1240.0, 780.0), |_| {});
    rndr_motion_ui::install(ui.app());
    ui.run("press cards/row/1/card/3D print/begin\ngone cards")
        .unwrap();
    ui
}

fn add(ui: &mut Ui, section: &str, name: &str) {
    ui.press(&format!("{LIBRARY}/sections/section/{section}"))
        .unwrap();
    let row = (0..2).find(|row| {
        let tile = format!("{LIBRARY}/rows/{row}/thing/{name}/tile/add");
        ui.press(&tile).is_ok()
    });
    assert!(row.is_some(), "no {name} in {section}");
}

/// Only a cube on the bed, 20 mm on each side.
fn cube() -> Ui {
    let mut ui = begin();
    ui.key("mod+a").unwrap();
    ui.key("delete").unwrap();
    assert!(ui.screen().document().objects().is_empty());
    ui.run("expect toolbar/right/ready 1 thing to fix").unwrap();
    add(&mut ui, "Shapes", "Cube");
    ui.run("expect toolbar/right/ready Ready to print").unwrap();
    ui
}

fn find(ui: &Ui, name: &str) -> Object {
    let mut all = ui.screen().document().objects().iter();
    all.find(|o| o.name == name).expect(name).clone()
}

fn rect(ui: &mut Ui, path: &str) -> Rect {
    let world = ui.app().world();
    let entity = rndr_kit::entity::<Editor>(world, path).expect(path);
    *world.get::<Rect>(entity).unwrap()
}

/// Where a place of the scene is in the view.
fn seen(ui: &mut Ui, at: Vec3) -> [f32; 2] {
    let camera = ui.screen().shown().lock().unwrap().camera;
    let all = rect(ui, VIEW);
    let size = [all.w, all.h];
    View { camera, size }.project(at).unwrap()
}

/// What of the scene is under a place of it, by its index and how high that is.
fn under(ui: &mut Ui, at: Vec3) -> Option<(usize, f32)> {
    let point = seen(ui, at);
    let all = rect(ui, VIEW);
    let scene = ui.screen().shown().lock().unwrap().clone();
    let size = [all.w, all.h];
    let view = View {
        camera: scene.camera,
        size,
    };
    let hit = scene.pick(view.share(point), view.aspect())?;
    Some((hit.cube, view.place(point, hit.distance).y))
}

fn field(name: &str, axis: &str) -> String {
    format!("{PANEL}/property/{name}/set/axes/axis/{axis}/value")
}

fn type_in(ui: &mut Ui, name: &str, axis: &str, text: &str) {
    write(ui, &field(name, axis), text);
}

/// Replace what is in a field.
fn write(ui: &mut Ui, path: &str, text: &str) {
    ui.type_text(path, "").unwrap();
    ui.key("mod+a").unwrap();
    ui.type_text(path, text).unwrap();
    ui.key("enter").unwrap();
}

#[test]
fn a_shape_is_measured_in_millimetres_with_z_up() {
    let mut ui = cube();
    ui.run(&format!(
        "expect {} 20
         expect {} 0",
        field("Size", "Z"),
        field("Position", "Z"),
    ))
    .unwrap();
    type_in(&mut ui, "Size", "Z", "35.5");
    type_in(&mut ui, "Position", "Y", "12");
    let cube = find(&ui, "Cube");
    assert!((cube.scale.at(0.0) - Vec3::new(2.0, 3.55, 2.0)).length() < 1e-5);
    // It grew up from the bed, and went to the back.
    assert!((cube.position.at(0.0) - Vec3::new(0.0, 0.0, -1.2)).length() < 1e-5);
    ui.run("expect toolbar/right/ready Ready to print").unwrap();
}

#[test]
fn a_hole_is_cut_at_once_and_goes_along_with_what_it_is_in() {
    let mut ui = cube();
    // The top of the cube is there, and then it isn't.
    let top = Vec3::Y * 2.0;
    assert!((under(&mut ui, top).unwrap().1 - 2.0).abs() < 1e-3);
    add(&mut ui, "Holes", "Cylinder");
    let hole = find(&ui, "Hole");
    assert!(hole.hole);
    assert_eq!(hole.parent(), Some(find(&ui, "Cube").id()));
    ui.press("middle/center/tools/rest/holes").unwrap();
    let (first, high) = under(&mut ui, top).unwrap();
    assert!(first == 0 && high < 1.9, "{high}");
    ui.press("middle/center/tools/rest/holes").unwrap();
    // The hole itself can be reached in there.
    assert_eq!(under(&mut ui, top).unwrap().0, 1);

    let press = seen(&mut ui, top);
    ui.press("toolbar/right/ready").unwrap();
    ui.drag_on(VIEW, &[press, press]).unwrap();
    ui.run(&format!("expect {PANEL}/object/name Hole")).unwrap();
    let before = (find(&ui, "Hole"), find(&ui, "Cube"));
    let to = [press[0] + 30.0, press[1]];
    ui.drag_on(VIEW, &[press, [press[0] + 15.0, press[1]], to])
        .unwrap();
    assert_ne!(find(&ui, "Hole").position, before.0.position);
    assert_eq!(find(&ui, "Cube").position, before.1.position);

    // Then it is solid, which is only a change of mind.
    ui.press(&format!("{PANEL}/object/solid/solid")).unwrap();
    assert!(!find(&ui, "Hole").hole);
    ui.key("mod+z").unwrap();
    assert!(find(&ui, "Hole").hole);
}

#[test]
fn a_hole_can_be_pulled_into_something() {
    let mut ui = cube();
    ui.press(&format!("{LIBRARY}/sections/section/Holes"))
        .unwrap();
    // The pictures slide to their place.
    ui.wait(500);
    let tile = format!("{LIBRARY}/rows/0/thing/Cube/tile/picture");
    let (from, view) = (rect(&mut ui, &tile), rect(&mut ui, VIEW));
    let at = seen(&mut ui, Vec3::new(0.5, 2.0, 0.5));
    let to = [view.x + at[0] - from.x, view.y + at[1] - from.y];
    ui.drag_on(&tile, &[[20.0, 20.0], [40.0, 24.0], to, to, to])
        .unwrap();
    let hole = find(&ui, "Hole");
    assert_eq!(hole.parent(), Some(find(&ui, "Cube").id()));
    let at = hole.position.at(0.0);
    // Through all of the cube, a little longer on each side.
    assert!((at - Vec3::new(0.5, -0.1, 0.5)).length() < 0.06, "{at}");
    assert!((hole.scale.at(0.0).y - 2.2).abs() < 1e-5);
    // It was one step.
    ui.key("mod+z").unwrap();
    assert_eq!(ui.screen().document().objects().len(), 1);
}

#[test]
fn what_hangs_in_the_air_is_put_down_with_a_button() {
    let mut ui = cube();
    type_in(&mut ui, "Position", "Z", "8");
    ui.run("expect toolbar/right/ready 1 thing to fix").unwrap();
    ui.press("toolbar/right/ready").unwrap();
    let fix = format!("{PANEL}/print/checks/fix/0");
    ui.run(&format!("expect {fix}/what Not on the bed"))
        .unwrap();
    ui.press(&format!("{fix}/does")).unwrap();
    assert_eq!(find(&ui, "Cube").position.at(0.0).y, 0.0);
    ui.run("expect toolbar/right/ready Ready to print").unwrap();
}

#[test]
fn everything_ready_made_can_be_printed_on_the_bed() {
    let mut ui = begin();
    for name in ["Cup", "Tray", "Stand", "Key tag"] {
        add(&mut ui, "Things", name);
        ui.run("expect toolbar/right/ready Ready to print").unwrap();
    }
}

#[test]
fn a_printer_of_another_size_is_another_bed() {
    let mut ui = cube();
    type_in(&mut ui, "Size", "X", "200");
    ui.run("expect toolbar/right/ready Ready to print").unwrap();
    ui.press("toolbar/right/ready").unwrap();
    let printer = format!("{PANEL}/print/printer");
    ui.press(&format!("{printer}/known/Bambu A1 mini")).unwrap();
    ui.run(&format!(
        "expect {PANEL}/print/checks/fix/0/what Larger than the printer
         press {PANEL}/print/checks/fix/0/does
         expect toolbar/right/ready Ready to print"
    ))
    .unwrap();
    write(&mut ui, &format!("{printer}/side/Wide/value"), "5");
    ui.run("expect toolbar/message/status 20 to 1000 mm")
        .unwrap();
}

#[test]
fn there_is_no_game_in_it() {
    let mut ui = begin();
    let before = ui.screen().document().clone();
    for key in ["space", "p", "k", "d"] {
        ui.key(key).unwrap();
    }
    assert!(!ui.screen().is_playing());
    assert_eq!(ui.screen().document(), &before);
    ui.run(
        "gone toolbar/right/play
         gone timeline
         expect middle/center/tools/tool/Move",
    )
    .unwrap();
}

#[test]
fn a_file_for_the_printer_is_saved_where_one_says() {
    let name = format!("rndr-print-{}", std::process::id());
    let folder = std::env::temp_dir().join(name);
    std::fs::create_dir_all(&folder).unwrap();
    let mut ui = cube();
    ui.press("toolbar/right/print").unwrap();
    let path = folder.join("mine.3mf");
    let dialog = ui.choose_file(Some(&path)).unwrap();
    assert_eq!(dialog.kind, FileDialogKind::Save);
    ui.frame();
    let bytes = std::fs::read(&path).unwrap();
    assert!(bytes.starts_with(b"PK"));
    ui.run("expect told/what mine.3mf").unwrap();

    // Without an end it gets the one that was asked for.
    ui.press("toolbar/right/ready").unwrap();
    ui.press(&format!("{PANEL}/print/save/kinds/stl")).unwrap();
    ui.choose_file(Some(&folder.join("other"))).unwrap();
    ui.frame();
    // A title, a count, and 12 triangles.
    let bytes = std::fs::read(folder.join("other.stl")).unwrap();
    assert_eq!(bytes.len(), 84 + 12 * 50);
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_shape_is_made_in_millimetres_too() {
    let mut ui = cube();
    ui.run(&format!(
        "press {LIBRARY}/sections/section/Shapes
         press {LIBRARY}/make
         expect middle/center/tools/rest/size 29 × 27 mm
         press bar/right/done
         gone bar"
    ))
    .unwrap();
    let star = find(&ui, "Star");
    assert!((star.scale.at(0.0).y - 0.3).abs() < 1e-5);
    ui.run("expect toolbar/right/ready Ready to print").unwrap();
}

#[test]
fn what_is_added_goes_beside_the_rest_while_the_bed_has_room() {
    let mut ui = begin();
    for name in ["Cup", "Tray"] {
        add(&mut ui, "Things", name);
        ui.run("expect toolbar/right/ready Ready to print").unwrap();
    }
    // Nothing is selected in the panel, so a hole goes through all of what came last.
    ui.press("toolbar/right/ready").unwrap();
    add(&mut ui, "Holes", "Cylinder");
    let hole = find(&ui, "Hole");
    assert_eq!(hole.parent(), Some(find(&ui, "Tray").id()));
}
