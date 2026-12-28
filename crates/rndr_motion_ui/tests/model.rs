//! Modeling something step by step, from a cube to a part of a game.

use rndr_core::Rect;
use rndr_kit::Harness;
use rndr_motion::glam::Vec3;
use rndr_motion::{Object, View, What};
use rndr_motion_ui::Editor;

type Ui = Harness<Editor>;

const VIEW: &str = "middle/center/viewport";
const LIBRARY: &str = "middle/scene/library/all";
const STEPS: &str = "middle/inspector/object/steps";

/// A workspace with only `name` in it.
fn begin(row: usize, name: &str) -> Ui {
    let mut ui = Harness::build(Editor::welcome(), (1240.0, 780.0), |_| {});
    rndr_motion_ui::install(ui.app());
    ui.run(&format!(
        "press cards/row/1/card/3D model/begin
         gone cards
         key mod+a
         key delete
         press {LIBRARY}/rows/{row}/thing/{name}/tile/add"
    ))
    .unwrap();
    ui
}

fn only(ui: &Ui) -> Object {
    let [object] = ui.screen().document().objects() else {
        panic!("there is more than one, or nothing");
    };
    object.clone()
}

/// How large it is in the scene.
fn size(ui: &Ui) -> Vec3 {
    only(ui).scale.at(0.0)
}

fn steps(ui: &Ui) -> Vec<What> {
    let object = only(ui);
    let design = object.form().and_then(|form| form.design());
    let all = design.expect("it has steps").steps.iter();
    all.map(|step| step.what.clone()).collect()
}

/// Where a place of the scene is in the view.
fn seen(ui: &mut Ui, at: Vec3) -> [f32; 2] {
    let camera = ui.screen().shown().lock().unwrap().camera;
    let world = ui.app().world();
    let entity = rndr_kit::entity::<Editor>(world, VIEW).unwrap();
    let all = *world.get::<Rect>(entity).unwrap();
    let size = [all.w, all.h];
    View { camera, size }.project(at).unwrap()
}

fn drag(ui: &mut Ui, from: Vec3, to: Vec3) {
    let [from, to] = [from, to].map(|at| seen(ui, at));
    let middle = [(from[0] + to[0]) * 0.5, (from[1] + to[1]) * 0.5];
    ui.drag_on(VIEW, &[from, middle, to, to]).unwrap();
}

fn click(ui: &mut Ui, at: Vec3) {
    let at = seen(ui, at);
    ui.drag_on(VIEW, &[at, at]).unwrap();
}

fn number(ui: &mut Ui, path: &str, value: &str) {
    ui.run(&format!(
        "type {path} 1
         key mod+a
         type {path} {value}
         key enter"
    ))
    .unwrap();
}

fn is_near(a: Vec3, b: Vec3) -> bool {
    a.abs_diff_eq(b, 0.002)
}

/// The top of the cube, and how large that is.
fn cube(ui: &Ui) -> (Vec3, Vec3) {
    let object = only(ui);
    let size = object.scale.at(0.0);
    (object.position.at(0.0) + Vec3::Y * size.y * 0.5, size)
}

#[test]
fn it_starts_with_nothing_of_a_game() {
    let mut ui = begin(0, "Cube");
    ui.run(
        "gone toolbar/right/play
         gone timeline
         expect toolbar/right/keep Save to My shapes",
    )
    .unwrap();
}

#[test]
fn a_side_is_pulled_out_and_that_can_be_undone() {
    let mut ui = begin(0, "Cube");
    let (top, before) = cube(&ui);
    ui.key("u").unwrap();
    drag(&mut ui, top, top + Vec3::Y * 0.5);
    let after = size(&ui);
    assert!(
        after.y > before.y + 0.3 && after.y < before.y + 0.7,
        "{after}"
    );
    assert!((after.x - before.x).abs() < 0.002 && (after.z - before.z).abs() < 0.002);
    // The bottom stayed where it was.
    let bottom = only(&ui).position.at(0.0).y - after.y * 0.5;
    assert!((bottom - (top.y - before.y)).abs() < 0.002);
    ui.key("mod+z").unwrap();
    assert_eq!(cube(&ui), (top, before));
}

#[test]
fn an_edge_is_beveled_to_an_exact_size() {
    let mut ui = begin(0, "Cube");
    let (top, before) = cube(&ui);
    ui.key("b").unwrap();
    click(&mut ui, top + Vec3::Z * before.z * 0.5);
    number(
        &mut ui,
        &format!("{STEPS}/step/1/set/number/Size/row/value"),
        "0.2",
    );
    let all = steps(&ui);
    let Some(What::Bevel {
        edges,
        size: 0.2,
        round: true,
    }) = all.last()
    else {
        panic!("{all:?}");
    };
    assert_eq!(edges.len(), 1);
    // The rest of the cube is as large as it was.
    assert!(is_near(size(&ui), before));

    // One that there is no room for is left out, and it says so.
    number(
        &mut ui,
        &format!("{STEPS}/step/1/set/number/Size/row/value"),
        "9",
    );
    ui.run(&format!("expect {STEPS}/step/1/problem no room"))
        .unwrap();
    ui.key("mod+z").unwrap();
    assert_eq!(steps(&ui), all);
    ui.run(&format!("gone {STEPS}/step/1/problem")).unwrap();

    ui.press(&format!("{STEPS}/step/1/set/round/all")).unwrap();
    let Some(What::Bevel { edges, .. }) = steps(&ui).pop() else {
        panic!("it is gone");
    };
    assert_eq!(edges.len(), 12);
}

#[test]
fn what_is_sketched_on_a_side_is_cut_in_or_stands_out() {
    let mut ui = begin(0, "Cube");
    let (top, before) = cube(&ui);
    ui.key("c").unwrap();
    click(&mut ui, top);
    ui.run("press bar/right/done\ngone bar").unwrap();
    let Some(What::Pull { cuts: true, .. }) = steps(&ui).pop() else {
        panic!("nothing was cut");
    };
    assert!(is_near(size(&ui), before));

    let step = format!("{STEPS}/step/1/set");
    ui.press(&format!("{step}/cuts/add")).unwrap();
    number(&mut ui, &format!("{step}/number/Depth/row/value"), "0.4");
    assert!(is_near(size(&ui), before + Vec3::Y * 0.4), "{}", size(&ui));

    // Taking the step out leaves the cube.
    ui.press(&format!("{step}/remove")).unwrap();
    assert_eq!(steps(&ui).len(), 1);
    assert!(is_near(size(&ui), before));
}

#[test]
fn leaving_the_board_changes_nothing() {
    let mut ui = begin(0, "Cube");
    let (top, _) = cube(&ui);
    let before = only(&ui);
    ui.key("c").unwrap();
    click(&mut ui, top);
    ui.run("press bar/leave\ngone bar").unwrap();
    assert_eq!(only(&ui), before);
}

#[test]
fn one_half_makes_the_other() {
    let mut ui = begin(0, "Cube");
    let (top, before) = cube(&ui);
    let half = before * 0.5;
    ui.key("u").unwrap();
    let side = top + Vec3::new(half.x, -half.y, 0.0);
    drag(&mut ui, side, side + Vec3::X * 0.5);
    let wider = size(&ui).x - before.x;
    assert!(wider > 0.2, "{wider}");
    ui.press(&format!("{STEPS}/mirror")).unwrap();
    let Some(What::Mirror { .. }) = steps(&ui).pop() else {
        panic!("there is no mirror");
    };
    let once = size(&ui);
    ui.key("mod+z").unwrap();
    assert!(!steps(&ui)
        .iter()
        .any(|what| matches!(what, What::Mirror { .. })));
    assert!(once.x > before.x);
}

#[test]
fn a_smooth_body_goes_through_its_cross_sections() {
    let mut ui = begin(1, "Body");
    let sections = |ui: &Ui| match &steps(ui)[0] {
        What::Blend { ribs, .. } => ribs.len(),
        other => panic!("{other:?}"),
    };
    let (count, before) = (sections(&ui), size(&ui));
    let ribs = format!("{STEPS}/step/0/set/ribs");
    ui.press(&format!("{ribs}/section/head/add")).unwrap();
    assert_eq!(sections(&ui), count + 1);
    // The new one follows what was there.
    assert!(is_near(size(&ui), before));
    ui.key("mod+z").unwrap();
    assert_eq!(sections(&ui), count);
}

#[test]
fn what_is_modeled_can_be_copied_into_a_game() {
    let mut ui = begin(0, "Cube");
    let (top, before) = cube(&ui);
    ui.key("b").unwrap();
    click(&mut ui, top + Vec3::Z * before.z * 0.5);
    assert_eq!(steps(&ui).len(), 2);
    let folder = std::env::temp_dir().join(format!("rndr-model-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    ui.run("key g\nkey mod+a\nkey mod+c\nkey mod+s").unwrap();
    ui.choose_file(Some(&folder.join("part.motion.json")))
        .unwrap();
    ui.frame();
    ui.run(
        "key mod+n
         press cards/row/0/card/Adventure/begin
         gone cards
         key mod+v",
    )
    .unwrap();
    let there = ui.screen().document().objects().last().unwrap().clone();
    assert_eq!(there.form().unwrap().design().unwrap().steps.len(), 2);
    // And it can be modeled further there.
    ui.press(&format!("middle/inspector/steps/step/1/row"))
        .unwrap();
    ui.run("press toolbar/right/play").unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
}
