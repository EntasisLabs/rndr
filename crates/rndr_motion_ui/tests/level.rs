//! Building a level in the editor, as a person would without a window.

use rndr_core::{platform_of, Input, Rect};
use rndr_kit::Harness;
use rndr_motion::glam::Vec3;
use rndr_motion::{Gizmo, Object, ObjectId, Placed, Role, Tool, View};
use rndr_motion_ui::Editor;

type Ui = Harness<Editor>;

fn open() -> Ui {
    let mut ui = Harness::build(Editor::default(), (1240.0, 780.0), |_| {});
    rndr_motion_ui::install(ui.app());
    ui.frame();
    ui
}

/// Hold or let go of Shift, Ctrl and Alt. It is Cmd on a Mac, where a click with Ctrl
/// is one with the other button.
fn hold(ui: &mut Ui, [shift, ctrl, alt]: [bool; 3]) {
    let is_mac = platform_of(ui.app().world()).primary_is_super();
    let input = ui.app().world_mut().resource_mut::<Input>().unwrap();
    (input.shift, input.alt) = (shift, alt);
    (input.ctrl, input.super_key) = (ctrl && !is_mac, ctrl && is_mac);
    ui.frame();
}

const NONE: [bool; 3] = [false; 3];
const SHIFT: [bool; 3] = [true, false, false];
const CTRL: [bool; 3] = [false, true, false];
const ALT: [bool; 3] = [false, false, true];

fn view(ui: &mut Ui) -> View {
    let camera = ui.screen().shown().lock().unwrap().camera;
    let world = ui.app().world();
    let view = rndr_kit::entity::<Editor>(world, "middle/center/viewport").unwrap();
    let rect = world.get::<Rect>(view).unwrap();
    View {
        camera,
        size: [rect.w, rect.h],
    }
}

/// Take something from the library, whichever section it is in.
fn add(ui: &mut Ui, name: &str) {
    let library = "middle/scene/library/all";
    for section in ["Level", "People", "Shapes"] {
        ui.press(&format!("{library}/sections/section/{section}"))
            .unwrap();
        for row in 0..6 {
            let tile = format!("{library}/rows/{row}/thing/{name}/tile/add");
            if ui.press(&tile).is_ok() {
                return;
            }
        }
    }
    panic!("no {name} in the library");
}

fn objects(ui: &Ui) -> Vec<Object> {
    ui.screen().document().objects().to_vec()
}

fn placed(ui: &Ui, id: ObjectId) -> Placed {
    ui.screen().document().placed(id, 0.0).unwrap()
}

/// Where things that aren't a part of another are.
fn places(ui: &Ui) -> Vec<Vec3> {
    let all = objects(ui).into_iter().filter(|o| o.parent().is_none());
    all.map(|o| placed(ui, o.id()).cube.position).collect()
}

fn list(ui: &mut Ui, name: &str) {
    let all = objects(ui);
    let object = all.iter().find(|o| o.name == name).unwrap();
    ui.press(&format!("middle/scene/objects/list/{}/name", object.id().0))
        .unwrap();
}

/// The end of a handle of what is selected.
fn tip(ui: &mut Ui, tool: Tool, axis: usize) -> [f32; 2] {
    let ids = ui.screen().selection();
    let mut handles = placed(ui, ids[0]);
    if ids.len() > 1 {
        let [low, high] = ui.screen().document().bounds(&ids, 0.0).unwrap();
        handles.joint = (low + high) * 0.5;
        handles.cube.rotation = Default::default();
        handles.base = Default::default();
    }
    let view = view(ui);
    if axis == Gizmo::MIDDLE {
        return view.project(handles.joint).unwrap();
    }
    let line = &Gizmo::new(tool, &handles, view).lines()[axis];
    match tool {
        Tool::Rotate => line[line.len() / 2],
        _ => *line.last().unwrap(),
    }
}

fn drag(ui: &mut Ui, from: [f32; 2], by: [f32; 2]) {
    let half = [from[0] + by[0] / 2.0, from[1] + by[1] / 2.0];
    let to = [from[0] + by[0], from[1] + by[1]];
    ui.drag_on("middle/center/viewport", &[from, half, to])
        .unwrap();
}

/// Three cubes side by side.
fn three() -> Ui {
    let mut ui = open();
    for _ in 0..2 {
        ui.key("mod+d").unwrap();
    }
    assert_eq!(ui.screen().selection().len(), 1);
    ui
}

#[test]
fn shift_adds_to_the_selection_and_takes_away() {
    let mut ui = three();
    let ids: Vec<ObjectId> = objects(&ui).iter().map(Object::id).collect();
    ui.key("mod+a").unwrap();
    ui.key("f").unwrap();
    list(&mut ui, "Cube");
    hold(&mut ui, SHIFT);
    list(&mut ui, "Cube 2");
    ui.run("expect middle/inspector/object/several/count 2 selected\ngone middle/inspector/object/name\ngone middle/inspector/property\ngone middle/inspector/more/joint")
        .unwrap();
    // In the viewport too.
    let third = placed(&ui, ids[2]).cube.position + Vec3::Y * 0.5;
    let third = view(&mut ui).project(third).unwrap();
    ui.drag_on("middle/center/viewport", &[third]).unwrap();
    assert_eq!(ui.screen().selection().len(), 3);
    ui.drag_on("middle/center/viewport", &[third]).unwrap();
    assert_eq!(ui.screen().selection().len(), 2);
    // Beside everything it changes nothing, and the view doesn't turn.
    let yaw = view(&mut ui).camera.yaw;
    ui.drag_on("middle/center/viewport", &[[4.0, 4.0]]).unwrap();
    drag(&mut ui, [4.0, 4.0], [20.0, 20.0]);
    assert_eq!(ui.screen().selection().len(), 2);
    assert_eq!(view(&mut ui).camera.yaw, yaw);
    // A box around all of them.
    ui.drag_on(
        "middle/center/viewport",
        &[[2.0, 2.0], [400.0, 300.0], [748.0, 688.0]],
    )
    .unwrap();
    assert_eq!(ui.screen().selection().len(), 3);

    hold(&mut ui, NONE);
    list(&mut ui, "Cube 2");
    assert_eq!(ui.screen().selection(), [ids[1]]);
    ui.key("mod+a").unwrap();
    assert_eq!(ui.screen().selection().len(), 3);
    ui.drag_on("middle/center/viewport", &[[4.0, 4.0]]).unwrap();
    assert!(ui.screen().selection().is_empty());
    ui.run("expect middle/inspector/sky").unwrap();
}

#[test]
fn everything_selected_changes_in_one_step() {
    let mut ui = three();
    ui.key("mod+a").unwrap();
    for (tool, key, by) in [
        (Tool::Move, "g", [40.0, 10.0]),
        (Tool::Rotate, "r", [30.0, 20.0]),
        (Tool::Scale, "s", [40.0, 10.0]),
    ] {
        ui.key(key).unwrap();
        let before = (objects(&ui), places(&ui));
        let from = tip(&mut ui, tool, 0);
        drag(&mut ui, from, by);
        let after = places(&ui);
        let went = after[0] - before.1[0];
        assert_ne!(objects(&ui), before.0, "{tool:?}");
        if tool == Tool::Move {
            assert!(went.x.abs() > 0.1);
            for (now, was) in after.iter().zip(&before.1) {
                assert!((*now - *was).distance(went) < 1e-5);
            }
        } else {
            let middle = |all: &[Vec3]| all.iter().sum::<Vec3>() / 3.0;
            assert!(middle(&after).distance(middle(&before.1)) < 1e-3);
        }
        ui.key("mod+z").unwrap();
        assert_eq!(objects(&ui), before.0, "{tool:?} is one step");
    }
    let before = objects(&ui);
    ui.press("middle/inspector/object/role/rows/2/role/Checkpoint")
        .unwrap();
    assert!(objects(&ui).iter().all(|o| o.role == Role::Checkpoint));
    let color = "middle/inspector/object/color/head/value";
    ui.type_text(color, "").unwrap();
    ui.key("mod+a").unwrap();
    assert_eq!(ui.screen().selection().len(), 3, "that was for the text");
    ui.type_text(color, "#102030").unwrap();
    ui.key("enter").unwrap();
    assert!(objects(&ui)
        .iter()
        .all(|o| o.color == objects(&ui)[0].color));
    ui.key("mod+z").unwrap();
    ui.key("mod+z").unwrap();
    assert_eq!(objects(&ui), before);
    ui.key("delete").unwrap();
    assert!(objects(&ui).is_empty());
    ui.key("mod+z").unwrap();
    assert_eq!(objects(&ui), before);
}

#[test]
fn a_duplicate_goes_beside_and_the_next_one_as_far_again() {
    let mut ui = open();
    ui.key("mod+d").unwrap();
    assert_eq!(places(&ui)[1] - places(&ui)[0], Vec3::X, "right next to it");
    ui.key("mod+d").unwrap();
    assert_eq!(places(&ui)[2].x, 2.0);
    // Stairs: up and along by hand, and then by itself.
    ui.press("middle/center/tools/rest/snap").unwrap();
    ui.key("f").unwrap();
    let up = tip(&mut ui, Tool::Move, 1);
    drag(&mut ui, up, [0.0, -90.0]);
    let step = places(&ui)[2] - places(&ui)[1];
    assert!(step.y >= 0.5 && (step.y * 2.0).fract() == 0.0, "{step}");
    ui.press("middle/center/tools/rest/duplicate").unwrap();
    ui.key("mod+d").unwrap();
    let all = places(&ui);
    assert_eq!([all[3] - all[2], all[4] - all[3]], [step; 2]);
    let names: Vec<String> = objects(&ui).iter().map(|o| o.name.clone()).collect();
    assert_eq!(names, ["Cube", "Cube 2", "Cube 3", "Cube 4", "Cube 5"]);
    let last = objects(&ui)[4].id();
    assert_eq!(ui.screen().selection(), [last]);
    ui.key("mod+z").unwrap();
    assert_eq!(objects(&ui).len(), 4);
}

#[test]
fn alt_pulls_off_a_copy_and_paste_goes_where_the_view_is() {
    let mut ui = open();
    let before = objects(&ui);
    hold(&mut ui, ALT);
    let along = tip(&mut ui, Tool::Move, 0);
    drag(&mut ui, along, [60.0, 20.0]);
    hold(&mut ui, NONE);
    let after = objects(&ui);
    assert_eq!((after.len(), &after[0]), (2, &before[0]));
    assert!(places(&ui)[1].x > 0.2);
    assert_eq!(ui.screen().selection(), [after[1].id()]);
    ui.key("mod+z").unwrap();
    assert_eq!(objects(&ui), before);

    ui.key("mod+a").unwrap();
    ui.key("mod+c").unwrap();
    ui.run("expect toolbar/message/status Copied").unwrap();
    // While typing, it is about the text.
    ui.type_text("middle/inspector/object/name", "").unwrap();
    ui.key("mod+v").unwrap();
    ui.key("mod+d").unwrap();
    assert_eq!(objects(&ui).len(), 1);
    ui.key("escape").unwrap();
    ui.key("mod+v").unwrap();
    ui.key("mod+v").unwrap();
    let all = places(&ui);
    assert_eq!(all.len(), 3);
    for (a, b) in [(0, 1), (0, 2), (1, 2)] {
        let apart = (all[a] - all[b]).abs();
        assert!(apart.max_element() >= 1.0, "not in each other: {all:?}");
        assert_eq!(all[a].y, all[b].y);
    }
}

#[test]
fn snapping_goes_in_steps_and_ctrl_turns_it_round() {
    let mut ui = open();
    let went = |ui: &mut Ui| {
        let from = tip(ui, Tool::Move, 0);
        drag(ui, from, [67.0, 20.0]);
        let x = objects(ui)[0].position.at(0.0).x;
        ui.key("mod+z").unwrap();
        x
    };
    let whole = |x: f32, step: f32| ((x / step).round() * step - x).abs() < 1e-4 && x != 0.0;
    assert!(!whole(went(&mut ui), 0.25));
    hold(&mut ui, CTRL);
    let held = went(&mut ui);
    assert!(whole(held, 0.5), "{held}");
    hold(&mut ui, NONE);
    ui.key("n").unwrap();
    ui.run("expect middle/center/tools/rest/snap Snap on\nexpect middle/center/tools/rest/step Step 0.5")
        .unwrap();
    assert!(whole(went(&mut ui), 0.5));
    hold(&mut ui, CTRL);
    assert!(!whole(went(&mut ui), 0.25));
    hold(&mut ui, NONE);
    ui.key("r").unwrap();
    let ring = tip(&mut ui, Tool::Rotate, 1);
    drag(&mut ui, ring, [50.0, 0.0]);
    let turn = objects(&ui)[0].rotation.at(0.0).y;
    assert!(whole(turn, 15.0), "{turn}");
}

#[test]
fn the_middle_handle_slides_over_the_ground_and_drop_puts_down() {
    let mut ui = open();
    add(&mut ui, "Platform");
    let platform = ui.screen().selection()[0];
    list(&mut ui, "Cube");
    let cube = ui.screen().selection()[0];
    let to = placed(&ui, platform).cube.position;
    let from = tip(&mut ui, Tool::Move, Gizmo::MIDDLE);
    let at = view(&mut ui).project(to.with_y(0.5)).unwrap();
    ui.drag_on("middle/center/viewport", &[from, at]).unwrap();
    let now = placed(&ui, cube).cube.position;
    assert!(now.distance(to.with_y(0.5)) < 0.3, "{now} {to}");
    ui.key("t").unwrap();
    let now = placed(&ui, cube).cube.position;
    assert!((now.y - 1.5).abs() < 1e-3, "on top of it: {now}");
    ui.key("mod+z").unwrap();
    assert_eq!(placed(&ui, cube).cube.position.y, 0.5);
}

#[test]
fn every_piece_is_one_step_and_stands_free() {
    let mut ui = open();
    let mut before = ui.screen().document().clone();
    for name in [
        "Floor",
        "Wall",
        "Platform",
        "Ramp",
        "Stairs",
        "Mover",
        "Crates",
        "Door",
        "Coin row",
        "Coin arc",
        "Hammer",
        "Lava",
        "Checkpoint",
        "Goal",
    ] {
        add(&mut ui, name);
        let now = ui.screen().document().clone();
        let ids = ui.screen().selection();
        assert!(now.objects().len() > before.objects().len(), "{name}");
        let is_new = |id: &ObjectId| before.object(*id).is_none();
        assert!(!ids.is_empty() && ids.iter().all(is_new), "{name}");
        // It isn't in anything that was there, but for the floor under it.
        let own = now.bounds(&ids, 0.0).unwrap();
        for object in before.objects().iter().filter(|o| o.name != "Floor") {
            let [low, high] = before.bounds(&[object.id()], 0.0).unwrap();
            let apart = |i: usize| own[0][i] >= high[i] - 0.03 || own[1][i] <= low[i] + 0.03;
            let is_floor = name == "Floor" || now.role(object.id()) != Role::Solid;
            assert!(
                is_floor || (0..3).any(apart),
                "{name} is in {}",
                object.name
            );
        }
        ui.key("mod+z").unwrap();
        assert_eq!(ui.screen().document(), &before, "{name}");
        ui.key("mod+shift+z").unwrap();
        before = now;
    }
    // Coins aren't parts of each other.
    let names: Vec<String> = objects(&ui).iter().map(|o| o.name.clone()).collect();
    assert!(names.contains(&"Coin 10".to_owned()), "{names:?}");
}

#[test]
fn a_click_takes_the_whole_and_the_next_one_a_part() {
    let mut ui = open();
    ui.key("delete").unwrap();
    add(&mut ui, "Figure");
    let find = |ui: &Ui, name: &str| {
        let all = objects(ui);
        all.iter().find(|o| o.name == name).unwrap().id()
    };
    let [figure, head] = ["Figure", "Head"].map(|name| find(&ui, name));
    let at = placed(&ui, head).cube.position;
    let at = view(&mut ui).project(at).unwrap();
    ui.drag_on("middle/center/viewport", &[[4.0, 4.0]]).unwrap();
    ui.drag_on("middle/center/viewport", &[at]).unwrap();
    assert_eq!(ui.screen().selection(), [figure]);
    ui.drag_on("middle/center/viewport", &[at]).unwrap();
    assert_eq!(ui.screen().selection(), [head]);

    // The middle of the Scale handles makes all of it larger.
    list(&mut ui, "Figure");
    ui.key("s").unwrap();
    let whole = |ui: &Ui| {
        let [low, high] = ui.screen().document().bounds(&[figure], 0.0).unwrap();
        high - low
    };
    let before = whole(&ui);
    let middle = tip(&mut ui, Tool::Scale, Gizmo::MIDDLE);
    drag(&mut ui, middle, [90.0, 0.0]);
    let grown = whole(&ui) / before;
    assert!(grown.distance(Vec3::splat(2.0)) < 0.05, "{grown}");
}
