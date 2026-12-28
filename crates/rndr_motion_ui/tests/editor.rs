//! The editor, driven as a person would without a window.

use rndr_core::{send, take_file_dialog, Color, FileChosen, FileDialogKind, Rect};
use rndr_kit::Harness;
use rndr_motion::glam::{self, Vec3};
use rndr_motion::{
    CameraPart, Ease, Face, Gizmo, MaterialPreset, Object, Placed, Property, Shape, Sky, SkyKind,
    Tool, View,
};
use rndr_motion_ui::Editor;

#[path = "../../rndr_motion/tests/person/mod.rs"]
mod person;

type Ui = Harness<Editor>;

fn open(editor: Editor) -> Ui {
    let mut ui = Harness::build(editor, (1240.0, 780.0), |_| {});
    rndr_motion_ui::install(ui.app());
    ui.frame();
    ui
}

fn editor() -> Ui {
    open(Editor::default())
}

/// To where things change over time.
fn animate(ui: &mut Ui) {
    ui.press("toolbar/work/animate").unwrap();
}

/// What is seldom changed.
fn more(ui: &mut Ui) {
    ui.press("middle/inspector/more/open").unwrap();
}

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

fn object(ui: &mut Ui, index: usize) -> Object {
    ui.screen().document().objects()[index].clone()
}

fn placed(ui: &mut Ui, index: usize) -> Placed {
    let document = ui.screen().document();
    document
        .placed(document.objects()[index].id(), 0.0)
        .unwrap()
}

/// The end of a handle on the first object.
fn tip(ui: &mut Ui, tool: Tool, axis: usize) -> [f32; 2] {
    let gizmo = Gizmo::new(tool, &placed(ui, 0), view(ui));
    let line = &gizmo.lines()[axis];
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

/// Replace what a field says, then press Enter.
fn fill(ui: &mut Ui, field: &str, text: &str) {
    ui.type_text(field, "").unwrap();
    ui.key("mod+a").unwrap();
    ui.type_text(field, text).unwrap();
    ui.key("enter").unwrap();
}

/// Where `frame` is on the timeline, in that row.
fn at(frame: f32, row: f32) -> String {
    let x = 124.0 + frame / 120.0 * (1240.0 - 124.0 - 34.0);
    format!("{x},{}", 26.0 + 26.0 * (row + 0.5))
}

#[test]
fn handles_change_only_what_they_say_and_undo_in_one_step() {
    for (tool, name, property) in [
        (Tool::Move, "Move", Property::Position),
        (Tool::Rotate, "Turn", Property::Rotation),
        (Tool::Scale, "Size", Property::Scale),
    ] {
        let mut ui = editor();
        let before = object(&mut ui, 0);
        ui.press(&format!("middle/center/tools/tool/{name}"))
            .unwrap();
        let from = tip(&mut ui, tool, 0);
        drag(&mut ui, from, [30.0, 25.0]);
        let after = object(&mut ui, 0);
        for other in Property::ALL {
            let same = before.track(other) == after.track(other);
            assert_eq!(same, other != property, "{name} on {other:?}");
        }
        let moved = after.track(property).at(0.0) - before.track(property).at(0.0);
        assert!(
            moved.x != 0.0 && moved.y == 0.0 && moved.z == 0.0,
            "{moved}"
        );
        ui.key("mod+z").unwrap();
        assert_eq!(object(&mut ui, 0), before);
        ui.key("mod+shift+z").unwrap();
        assert_eq!(object(&mut ui, 0), after);
    }
}

#[test]
fn clicking_selects_and_dragging_empty_space_turns_the_view() {
    let mut ui = editor();
    add(&mut ui, "Cube");
    ui.run("expect middle/inspector/object/name Cube 2")
        .unwrap();
    let first = object(&mut ui, 0).position.at(0.0) + Vec3::Y * 0.5;
    let on_first = view(&mut ui).project(first).unwrap();
    ui.drag_on("middle/center/viewport", &[on_first]).unwrap();
    animate(&mut ui);
    ui.press("middle/inspector/property/Position/set/head/keyed")
        .unwrap();
    assert_eq!(object(&mut ui, 0).position.keys().len(), 1);

    let camera = view(&mut ui).camera;
    drag(&mut ui, [20.0, 20.0], [60.0, 30.0]);
    assert_ne!(view(&mut ui).camera.yaw, camera.yaw);
    ui.press("toolbar/undo").unwrap();
    assert_eq!(
        object(&mut ui, 0).position.keys().len(),
        0,
        "turning the view isn't a step"
    );

    ui.drag_on("middle/center/viewport", &[[5.0, 5.0]]).unwrap();
    ui.run("expect middle/inspector/sky").unwrap();
}

#[test]
fn keys_animate_and_the_timeline_moves_them() {
    let mut ui = editor();
    animate(&mut ui);
    ui.press("middle/inspector/property/Position/set/head/keyed")
        .unwrap();
    ui.run(&format!(
        "drag timeline {} {}",
        at(10.0, 1.0),
        at(60.0, 1.0)
    ))
    .unwrap();
    ui.run("expect transport/time/now 2.00 s").unwrap();
    // Changing an animated value makes a key where the playhead is.
    let field = "middle/inspector/property/Position/set/axes/axis/X/value";
    fill(&mut ui, field, "3");
    let frames = |ui: &mut Ui| -> Vec<u32> {
        let keys = object(ui, 0).position;
        keys.keys().iter().map(|k| k.frame).collect()
    };
    assert_eq!(frames(&mut ui), [0, 60]);
    assert!((object(&mut ui, 0).position.at(30.0).x - 1.5).abs() < 1e-3);

    ui.run(&format!(
        "drag timeline {} {}",
        at(60.0, 0.0),
        at(90.0, 0.0)
    ))
    .unwrap();
    assert_eq!(frames(&mut ui), [0, 90]);
    ui.press("transport/ease/Steady").unwrap();
    assert_eq!(object(&mut ui, 0).position.keys()[1].ease, Ease::Linear);
    ui.key("delete").unwrap();
    assert_eq!(frames(&mut ui), [0], "the key goes, not the object");
    ui.key("delete").unwrap();
    assert!(ui.screen().document().objects().is_empty());
}

#[test]
fn space_plays_and_stops() {
    let mut ui = editor();
    animate(&mut ui);
    ui.press("transport/start").unwrap();
    ui.key("space").unwrap();
    assert!(
        ui.screen().is_playing(),
        "a clicked button gives Space back"
    );
    ui.wait(500);
    ui.key("space").unwrap();
    assert!(!ui.screen().is_playing());
    let tree = ui.tree();
    let time = tree.lines().find(|l| l.contains("now: Text")).unwrap();
    let seconds = time.split('"').nth(1).unwrap().trim_end_matches(" s");
    let seconds: f32 = seconds.parse().unwrap();
    assert!((0.43..=0.6).contains(&seconds), "{seconds}");
}

#[test]
fn typing_is_not_a_shortcut_and_bad_numbers_change_nothing() {
    let mut ui = editor();
    let name = "middle/inspector/object/name";
    ui.type_text(name, "").unwrap();
    ui.key("mod+a").unwrap();
    ui.type_text(name, "desk").unwrap();
    ui.key("space").unwrap();
    assert!(!ui.screen().is_playing());
    // Typing somewhere else accepts it.
    let scale = "middle/inspector/property/Size/set/axes/axis/Y/value";
    fill(&mut ui, scale, "no");
    assert_eq!(object(&mut ui, 0).name, "desk");
    ui.run("expect toolbar/message/status not a number")
        .unwrap();
    fill(&mut ui, scale, "-2");
    ui.run("expect toolbar/message/status above 0").unwrap();
    ui.type_text(scale, "7").unwrap();
    ui.key("escape").unwrap();
    ui.run(&format!("expect {scale} value=\"1\"")).unwrap();
    ui.key("space").unwrap();
    assert!(ui.screen().is_playing(), "Escape leaves the field");
    assert_eq!(object(&mut ui, 0).scale.at(0.0), Vec3::ONE);
}

#[test]
fn drawing_stays_on_the_face_it_started_on() {
    let mut ui = editor();
    ui.press("middle/center/tools/tool/Draw").unwrap();
    let top = object(&mut ui, 0).position.at(0.0) + Vec3::Y * 0.5;
    let from = view(&mut ui).project(top).unwrap();
    // The last point is off the cube.
    ui.drag_on(
        "middle/center/viewport",
        &[from, [from[0] + 20.0, from[1]], [5.0, 5.0]],
    )
    .unwrap();
    let drawn = object(&mut ui, 0);
    assert_eq!(drawn.drawings.keys().collect::<Vec<_>>(), [&Face::Top]);
    assert_eq!(drawn.drawings[&Face::Top].inks()[0].points.len(), 2);
    ui.key("mod+z").unwrap();
    assert!(object(&mut ui, 0).drawings.is_empty());
}

#[test]
fn the_pen_has_a_colour_and_a_width_and_the_eraser_takes_strokes() {
    let mut ui = editor();
    let pen = |rest: &str| format!("middle/inspector/pen/{rest}");
    ui.press("middle/center/tools/tool/Draw").unwrap();
    ui.run("gone middle/inspector/property\ngone middle/inspector/object/name")
        .unwrap();
    // The last on the first row, then the fourth on the second.
    ui.drag_on(&pen("swatches"), &[[221.0, 17.0]]).unwrap();
    ui.run("expect middle/inspector/pen/color/value #f2d3b0")
        .unwrap();
    ui.drag_on(&pen("swatches"), &[[119.0, 51.0]]).unwrap();
    fill(&mut ui, &pen("size/value"), "20");
    let top = object(&mut ui, 0).position.at(0.0) + Vec3::Y * 0.5;
    let at = view(&mut ui).project(top).unwrap();
    let across = |y: f32| [[at[0] - 40.0, at[1] + y], [at[0] + 40.0, at[1] + y]];
    ui.drag_on("middle/center/viewport", &across(-15.0))
        .unwrap();
    ui.key("]").unwrap();
    fill(&mut ui, &pen("color/value"), "#112233");
    fill(&mut ui, &pen("size/value"), "500");
    ui.run("expect toolbar/message/status from 1 to 200")
        .unwrap();
    ui.key("escape").unwrap();
    ui.drag_on("middle/center/viewport", &across(15.0)).unwrap();
    let inks = object(&mut ui, 0).drawings[&Face::Top].inks().to_vec();
    assert_eq!(inks.len(), 2);
    assert_eq!((inks[0].width, inks[0].color.g > 0.6), (20.0, true));
    assert_eq!((inks[1].width, inks[1].color.b), (25.0, 51.0 / 255.0));

    // Quickly down the middle, over both.
    let before = ui.screen().document().clone();
    ui.key("e").unwrap();
    let down = [[at[0], at[1] - 24.0], [at[0], at[1] + 24.0]];
    ui.drag_on("middle/center/viewport", &down).unwrap();
    assert!(object(&mut ui, 0).drawings.is_empty());
    ui.key("mod+z").unwrap();
    assert_eq!(ui.screen().document(), &before, "one step");
    // A press beside everything still turns the view.
    let yaw = view(&mut ui).camera.yaw;
    drag(&mut ui, [20.0, 20.0], [60.0, 0.0]);
    assert_ne!(view(&mut ui).camera.yaw, yaw);
    assert_eq!(ui.screen().document(), &before);
    ui.press("middle/center/tools/tool/Move").unwrap();
    ui.run("expect middle/inspector/object/name Cube\ngone middle/inspector/pen")
        .unwrap();
}

#[test]
fn a_figure_is_posed_by_its_joints() {
    let mut ui = editor();
    add(&mut ui, "Figure");
    let find = |ui: &mut Ui, name: &str| {
        let mut objects = ui.screen().document().objects().iter();
        objects.position(|o| o.name == name).unwrap()
    };
    let list = |name: usize| format!("middle/scene/objects/list/{}/name", name + 1);
    let root = find(&mut ui, "Figure");
    let [upper, hand, chest] =
        ["Left upper arm", "Left hand", "Chest"].map(|name| find(&mut ui, name));
    assert_eq!(ui.screen().document().objects().len(), 16);
    ui.run("expect middle/inspector/object/name Figure")
        .unwrap();
    // The whole pose at once.
    ui.key("k").unwrap();
    for part in root..16 {
        assert_eq!(object(&mut ui, part).rotation.keys().len(), 1);
    }

    ui.press(&format!("middle/scene/objects/list/{}/unfold", root + 1))
        .unwrap();
    ui.press(&list(upper)).unwrap();
    ui.press("middle/center/tools/tool/Turn").unwrap();
    let before = [upper, hand, chest].map(|i| placed(&mut ui, i));
    let gizmo = Gizmo::new(Tool::Rotate, &before[0], view(&mut ui));
    let ring = &gizmo.lines()[2];
    drag(&mut ui, ring[ring.len() / 2], [25.0, 25.0]);
    let after = [upper, hand, chest].map(|i| placed(&mut ui, i));
    assert!(before[0].joint.distance(after[0].joint) < 1e-4, "shoulder");
    assert!(before[1].joint.distance(after[1].joint) > 0.05, "hand");
    assert_eq!(before[2].cube.position, after[2].cube.position);
    let reach = |p: &[Placed; 3]| p[0].joint.distance(p[1].joint);
    assert!((reach(&before) - reach(&after)).abs() < 1e-4);

    ui.press(&list(root)).unwrap();
    add(&mut ui, "Figure");
    ui.run("expect middle/inspector/object/name Figure 2")
        .unwrap();
    ui.key("delete").unwrap();
    assert_eq!(ui.screen().document().objects().len(), 16);
}

#[test]
fn pulling_a_hand_bends_the_arm() {
    let mut ui = editor();
    let find = |ui: &mut Ui, name: &str| {
        let mut objects = ui.screen().document().objects().iter();
        objects.position(|o| o.name == name).unwrap()
    };
    add(&mut ui, "Figure");
    ui.key("p").unwrap();
    let start = ui.screen().document().clone();
    let hand = find(&mut ui, "Left hand");
    let at = |ui: &mut Ui| {
        let hand = placed(ui, hand).cube.position;
        view(ui).project(hand).unwrap()
    };
    let from = at(&mut ui);
    // A click only selects.
    ui.drag_on("middle/center/viewport", &[from]).unwrap();
    drag(&mut ui, from, [1.0, 1.0]);
    ui.run("expect middle/inspector/object/name Left hand")
        .unwrap();
    assert_eq!(ui.screen().document(), &start);

    drag(&mut ui, from, [30.0, -60.0]);
    let to = at(&mut ui);
    let off = (to[0] - from[0] - 30.0).hypot(to[1] - from[1] + 60.0);
    // It was held by its front, and turns with the arm.
    assert!(off < 15.0, "the hand is under the pointer: {off}");
    let now = ui.screen().document().clone();
    let turned = now.objects().iter().zip(start.objects());
    let turned = turned.filter(|(now, was)| now != was).map(|(o, _)| &o.name);
    let want = ["Left upper arm", "Left forearm"];
    assert_eq!(turned.collect::<Vec<_>>(), want);
    ui.key("mod+z").unwrap();
    assert_eq!(ui.screen().document(), &start, "one step");

    // Something on its own stays put, and the view turns.
    let yaw = view(&mut ui).camera.yaw;
    let cube = placed(&mut ui, 0).cube.position;
    let on_cube = view(&mut ui).project(cube).unwrap();
    drag(&mut ui, on_cube, [40.0, 0.0]);
    assert_eq!(ui.screen().document(), &start);
    assert_ne!(view(&mut ui).camera.yaw, yaw);
}

#[test]
fn planted_feet_stay_while_the_hips_move() {
    let mut ui = editor();
    ui.key("delete").unwrap();
    add(&mut ui, "Figure");
    let find = |ui: &mut Ui, name: &str| {
        let mut objects = ui.screen().document().objects().iter();
        objects.position(|o| o.name == name).unwrap()
    };
    let parts = ["Figure", "Left shin", "Left foot", "Right foot"];
    let parts = parts.map(|name| find(&mut ui, name));
    let places = |ui: &mut Ui| parts.map(|i| placed(ui, i).joint);
    let before = places(&mut ui);
    ui.key("p").unwrap();
    // Between the thighs, on the front of the hips.
    let from = view(&mut ui)
        .project(before[0] + Vec3::new(0.0, 0.0, 0.13))
        .unwrap();
    drag(&mut ui, from, [0.0, 45.0]);
    let after = places(&mut ui);
    assert!(before[0].y - after[0].y > 0.2, "down");
    assert!(after[1].z - before[1].z > 0.1, "the knee goes forward");
    for foot in [2, 3] {
        assert!(before[foot].distance(after[foot]) < 1e-4);
    }
    ui.key("mod+z").unwrap();

    // The Move tool takes all of it.
    ui.key("g").unwrap();
    let gizmo = Gizmo::new(Tool::Move, &placed(&mut ui, parts[0]), view(&mut ui));
    let tip = *gizmo.lines()[0].last().unwrap();
    drag(&mut ui, tip, [60.0, 10.0]);
    let after = places(&mut ui);
    let moved = after[0] - before[0];
    assert!(moved.x > 0.1);
    for (now, was) in after.iter().zip(&before) {
        assert!((*now - *was).distance(moved) < 1e-4);
    }

    more(&mut ui);
    let list = |part: usize| format!("middle/scene/objects/list/{}/name", part + 2);
    let plant = "middle/inspector/more/attached/planted";
    ui.press(&format!(
        "middle/scene/objects/list/{}/unfold",
        parts[0] + 2
    ))
    .unwrap();
    ui.press(&list(parts[1])).unwrap();
    ui.run("expect middle/inspector/more/attached/held Left foot is planted")
        .unwrap();
    ui.run(&format!("gone {plant}")).unwrap();
    ui.press(&list(parts[2])).unwrap();
    ui.press(&format!("{plant}/change")).unwrap();
    ui.run(&format!("expect {plant}/name Not planted")).unwrap();
    let now = places(&mut ui);
    assert!(now[2].distance(after[2]) < 1e-3, "it stays where it was");
    ui.press(&format!("{plant}/change")).unwrap();
    ui.run(&format!("expect {plant}/change Let go")).unwrap();
}

#[test]
fn a_model_is_imported_and_posed() {
    let folder = std::env::temp_dir().join(format!("rndr-motion-model-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("Ann.glb");
    std::fs::write(&path, person::glb()).unwrap();
    let mut editor = Editor::default();
    editor.import(&folder.join("nobody.glb"));
    assert_eq!(editor.document().objects().len(), 1);
    editor.import(&path);
    std::fs::remove_dir_all(&folder).unwrap();
    let mut ui = open(editor);
    // Clear of the cube that was there.
    let objects = ui.screen().document().objects().to_vec();
    assert_eq!(objects.len(), 24);
    assert!(objects[1].position.at(0.0).x > 1.3);
    ui.run("expect middle/inspector/object/name Ann").unwrap();
    ui.run("gone middle/inspector/object/color").unwrap();

    let find = |name: &str| objects.iter().position(|o| o.name == name).unwrap();
    let [arm, elbow, hand] = ["LeftArm", "LeftForeArm", "LeftHand"].map(find);
    let before = [arm, elbow, hand].map(|i| placed(&mut ui, i).joint);
    ui.key("f").unwrap();
    ui.key("p").unwrap();
    let at = view(&mut ui)
        .project(placed(&mut ui, hand).cube.position)
        .unwrap();
    drag(&mut ui, at, [-40.0, -30.0]);
    let after = [arm, elbow, hand].map(|i| placed(&mut ui, i).joint);
    assert!(after[2].distance(before[2]) > 0.1, "the hand follows");
    assert!(after[0].distance(before[0]) < 1e-4, "the shoulder doesn't");
    let long = |[a, b, c]: [Vec3; 3]| [a.distance(b), b.distance(c)];
    for (now, was) in long(after).into_iter().zip(long(before)) {
        assert!((now - was).abs() < 1e-4);
    }

    // Nothing to draw on, and its bones are put away with something else picked.
    ui.key("d").unwrap();
    let at = view(&mut ui)
        .project(placed(&mut ui, find("Head")).cube.position)
        .unwrap();
    drag(&mut ui, at, [5.0, 5.0]);
    ui.run("expect toolbar/message/status can't be drawn on")
        .unwrap();
    let bone = format!("middle/scene/objects/list/{}/name", hand + 1);
    ui.run(&format!("expect {bone} LeftHand")).unwrap();
    ui.press("middle/scene/objects/list/1/name").unwrap();
    ui.run("wait 1000").unwrap();
    ui.run(&format!("gone {bone}")).unwrap();
    ui.run("expect middle/scene/objects/list/2/name Ann")
        .unwrap();
}

#[test]
fn an_object_is_attached_to_the_next_one_picked() {
    let mut ui = editor();
    ui.key("mod+d").unwrap();
    more(&mut ui);
    let attached = "middle/inspector/more/attached";
    let head = |rest: &str| format!("{attached}/head/{rest}");
    let first = placed(&mut ui, 0).cube.position;
    let before = placed(&mut ui, 1);
    let start = ui.screen().document().clone();

    ui.press(&head("attach")).unwrap();
    ui.run(&format!("expect {attached}/note Escape")).unwrap();
    ui.key("escape").unwrap();
    ui.run(&format!("gone {attached}/note")).unwrap();

    // Turning the view and missing don't give up.
    ui.press(&head("attach")).unwrap();
    drag(&mut ui, [20.0, 20.0], [40.0, 0.0]);
    ui.drag_on("middle/center/viewport", &[[5.0, 5.0]]).unwrap();
    ui.press("middle/scene/objects/list/2/name").unwrap();
    ui.run("expect toolbar/message/status to itself").unwrap();
    assert_eq!(ui.screen().document(), &start);
    ui.press(&head("attach")).unwrap();
    let on_first = view(&mut ui).project(first).unwrap();
    ui.drag_on("middle/center/viewport", &[on_first]).unwrap();
    ui.run(&format!("expect {attached}/head/name Attached to Cube"))
        .unwrap();
    let after = placed(&mut ui, 1);
    assert!(after.cube.position.distance(before.cube.position) < 1e-5);

    ui.press("middle/scene/objects/list/1/name").unwrap();
    fill(
        &mut ui,
        "middle/inspector/property/Position/set/axes/axis/Y/value",
        "2.5",
    );
    let lifted = placed(&mut ui, 1).cube.position - before.cube.position;
    assert!(lifted.distance(Vec3::Y * 2.0) < 1e-4, "{lifted}");

    ui.press("middle/scene/objects/list/1/unfold").unwrap();
    ui.press("middle/scene/objects/list/2/name").unwrap();
    ui.press("middle/inspector/more/joint/head/places/place/Top")
        .unwrap();
    ui.run("expect middle/inspector/more/joint/axes/axis/Y/value 0.5")
        .unwrap();
    let now = placed(&mut ui, 1);
    assert!((now.joint - now.cube.position).distance(Vec3::Y * 0.5) < 1e-5);
    ui.press(&head("change")).unwrap();
    ui.run(&format!("expect {attached}/head/name Not attached"))
        .unwrap();
    let left = placed(&mut ui, 1).cube.position;
    assert!(left.distance(now.cube.position) < 1e-5);
}

#[test]
fn a_saved_file_opens_as_it_was() {
    let folder = std::env::temp_dir().join(format!("rndr-motion-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("scene.json");
    let mut ui = open(Editor::open(&path).unwrap());
    add(&mut ui, "Cube");
    assert!(ui.screen().is_changed());
    ui.press("toolbar/save").unwrap();
    assert!(!ui.screen().is_changed());
    let saved = ui.screen().document().clone();
    assert_eq!(Editor::open(&path).unwrap().document(), &saved);
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);

    std::fs::write(&path, "{").unwrap();
    assert!(Editor::open(&path).is_err());
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn the_light_is_aimed_and_set_like_anything_else() {
    let mut ui = editor();
    let light = |ui: &mut Ui| ui.screen().document().light();
    let first = light(&mut ui);
    ui.press("middle/scene/objects/all/Sky and light/pick")
        .unwrap();
    ui.run("gone middle/inspector/object/name\ngone middle/inspector/light/reset")
        .unwrap();
    let pad = "middle/inspector/light/aim/pad";
    ui.drag_on(pad, &[[120.0, 75.0], [100.0, 60.0], [160.0, 75.0]])
        .unwrap();
    // Right of the middle lights the scene from the viewer's right.
    let yaw = view(&mut ui).camera.yaw.to_degrees();
    let [around, up] = light(&mut ui).angles();
    assert!((around - yaw - 90.0).abs() < 2.0, "{around} {yaw}");
    assert!(up > 10.0 && up < 80.0, "{up}");
    ui.key("mod+z").unwrap();
    assert_eq!(light(&mut ui), first, "one step");

    ui.run("gone middle/inspector/light/number").unwrap();
    ui.press("middle/inspector/light/more").unwrap();
    let value = |name: &str| format!("middle/inspector/light/number/{name}/value");
    fill(&mut ui, &value("Up"), "90");
    fill(&mut ui, &value("Softness"), "0.2");
    fill(&mut ui, "middle/inspector/light/color/value", "#ffcc88");
    let set = light(&mut ui);
    assert!(set.angles()[1] > 89.9);
    let [was, _] = first.angles();
    assert!((set.angles()[0] - was).abs() < 0.1, "overhead keeps it");
    assert_eq!((set.softness, set.color.r), (0.2, 1.0));
    fill(&mut ui, &value("Strength"), "-1");
    ui.run("expect toolbar/message/status Strength").unwrap();
    assert_eq!(light(&mut ui), set);
    ui.key("delete").unwrap();
    assert_eq!(ui.screen().document().objects().len(), 1);
    ui.press("middle/inspector/light/reset").unwrap();
    assert_eq!(light(&mut ui), first);
}

#[test]
fn the_length_frame_rate_and_size_can_be_set() {
    let mut ui = editor();
    animate(&mut ui);
    ui.press("middle/inspector/property/Position/set/head/keyed")
        .unwrap();
    ui.run(&format!("drag timeline {} {}", at(0.0, 0.0), at(90.0, 0.0)))
        .unwrap();
    ui.press("toolbar/right/share").unwrap();
    let value = |name: &str| format!("middle/inspector/video/set/number/{name}/value");
    // The playhead stays at three seconds, and so does the key.
    fill(&mut ui, &value("Frames a second"), "60");
    ui.run("expect transport/time/now 3.00 s").unwrap();
    assert!(object(&mut ui, 0).position.key(180).is_some());
    ui.key("mod+z").unwrap();
    ui.run("expect transport/time/now 3.00 s").unwrap();

    fill(&mut ui, &value("Length (seconds)"), "2");
    ui.run("expect transport/time/now 2.00 s").unwrap();
    assert!(object(&mut ui, 0).position.key(90).is_some(), "kept");
    fill(&mut ui, &value("Length (seconds)"), "0");
    ui.run("expect toolbar/message/status The length").unwrap();
    ui.key("escape").unwrap();
    fill(&mut ui, &value("Frames a second"), "29.97");
    ui.run("expect toolbar/message/status whole number")
        .unwrap();
    ui.key("escape").unwrap();

    ui.press("middle/inspector/video/set/sizes/1/size/Portrait")
        .unwrap();
    assert_eq!(ui.screen().document().size(), [1080, 1920]);
    fill(&mut ui, &value("Width"), "1081");
    ui.run("expect toolbar/message/status even").unwrap();
    assert_eq!(ui.screen().document().size(), [1080, 1920]);
    assert_eq!(ui.screen().document().fps(), 30);
}

#[test]
fn export_writes_beside_the_scene_and_can_be_cancelled() {
    let folder = std::env::temp_dir().join(format!("rndr-export-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let mut ui = open(Editor::open(&folder.join("logo.motion.json")).unwrap());
    ui.press("toolbar/right/share").unwrap();
    ui.press("middle/inspector/video/film/make").unwrap();
    ui.run(
        "expect middle/inspector/video/film/make Cancel\nexpect toolbar/message/status Exporting",
    )
    .unwrap();
    // The editor is still usable meanwhile.
    add(&mut ui, "Cube");
    ui.press("toolbar/right/share").unwrap();
    ui.press("middle/inspector/video/film/make").unwrap();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while ui
        .run("expect toolbar/message/status Export cancelled")
        .is_err()
    {
        assert!(std::time::Instant::now() < end, "{}", ui.tree());
        std::thread::sleep(std::time::Duration::from_millis(5));
        ui.frame();
    }
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn export_game_asks_where_and_says_what_a_friend_has_to_do() {
    let folder = std::env::temp_dir().join(format!("rndr-export-game-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let mut ui = open(Editor::open(&folder.join("run.motion.json")).unwrap());
    let wait = |ui: &mut Ui, says: &str| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while ui.run(&format!("expect told/what {says}")).is_err() {
            assert!(std::time::Instant::now() < end, "{}", ui.tree());
            std::thread::sleep(std::time::Duration::from_millis(5));
            ui.frame();
        }
    };
    ui.press("toolbar/right/share").unwrap();
    ui.press("middle/inspector/video/game/make").unwrap();
    ui.frame();
    let dialog = take_file_dialog(ui.app().world_mut()).unwrap();
    assert_eq!(dialog.kind, FileDialogKind::Save);
    let name = dialog.file_name.unwrap();
    assert!(name.starts_with("run"), "{name}");
    let to = dialog.directory.unwrap().join(&name);
    // Something else that is there is left alone.
    std::fs::write(&to, "mine").unwrap();
    for made in [false, true] {
        let path = Some(to.clone());
        send(ui.app().world_mut(), FileChosen { path });
        ui.frame();
        wait(&mut ui, if made { "Made" } else { "something else" });
        ui.press("told/close").unwrap();
        ui.run("gone told").unwrap();
        if !made {
            assert_eq!(std::fs::read_to_string(&to).unwrap(), "mine");
            std::fs::remove_file(&to).unwrap();
            ui.press("toolbar/right/share").unwrap();
            ui.press("middle/inspector/video/game/make").unwrap();
            ui.frame();
            take_file_dialog(ui.app().world_mut()).unwrap();
        }
    }
    assert!(to.is_dir() && !ui.screen().is_changed());
    std::fs::remove_dir_all(&folder).unwrap();

    ui.press("middle/scene/objects/list/1/name").unwrap();
    ui.key("delete").unwrap();
    ui.press("toolbar/right/share").unwrap();
    ui.press("middle/inspector/video/game/make").unwrap();
    ui.frame();
    assert_eq!(take_file_dialog(ui.app().world_mut()), None);
    ui.run("expect toolbar/message/status Add something to play as")
        .unwrap();
}

/// Where the camera is and what it looks at.
fn pose(ui: &mut Ui, frame: f32) -> [Vec3; 2] {
    let camera = ui.screen().document().camera().unwrap();
    [camera.position.at(frame), camera.target.at(frame)]
}

fn camera_keys(ui: &mut Ui, part: CameraPart) -> Vec<(u32, Ease)> {
    let camera = ui.screen().document().camera().unwrap();
    let keys = camera.track(part).keys();
    keys.iter().map(|k| (k.frame, k.ease)).collect()
}

const CAMERA: &str = "middle/inspector/camera";

/// A camera at one place on frame 0, and at another on frame 60, where the
/// playhead is.
fn filmed() -> Ui {
    let mut ui = editor();
    animate(&mut ui);
    ui.press("middle/scene/objects/all/Camera/pick").unwrap();
    ui.run("gone middle/inspector/property\ngone middle/inspector/camera/remove")
        .unwrap();
    ui.press(&format!("{CAMERA}/place")).unwrap();
    ui.press("transport/key_all").unwrap();
    ui.drag_on("timeline", &[at_point(60.0, 1.0)]).unwrap();
    drag(&mut ui, [20.0, 20.0], [150.0, 30.0]);
    ui.press(&format!("{CAMERA}/place")).unwrap();
    ui
}

fn at_point(frame: f32, row: f32) -> [f32; 2] {
    let at = at(frame, row);
    let (x, y) = at.split_once(',').unwrap();
    [x.parse().unwrap(), y.parse().unwrap()]
}

#[test]
fn a_camera_is_made_from_the_view_and_follows_its_keys() {
    let mut ui = editor();
    let first = view(&mut ui).camera;
    ui.press("middle/scene/objects/all/Camera/pick").unwrap();
    ui.press(&format!("{CAMERA}/place")).unwrap();
    assert_eq!(pose(&mut ui, 0.0), [first.eye(), first.target]);
    assert!(camera_keys(&mut ui, CameraPart::Target).is_empty());
    ui.key("mod+z").unwrap();
    assert!(ui.screen().document().camera().is_none(), "one step");

    let mut ui = filmed();
    let second = view(&mut ui).camera;
    assert_eq!(pose(&mut ui, 0.0)[0], first.eye());
    assert_eq!(pose(&mut ui, 60.0)[0], second.eye());
    let smooth = [(0, Ease::Smooth), (60, Ease::Smooth)];
    for part in CameraPart::ALL {
        assert_eq!(camera_keys(&mut ui, part), smooth);
    }
    // The numbers and keys work as an object's do.
    let x = "middle/inspector/property/Looks at/set/axes/axis/X/value";
    fill(&mut ui, x, "1.5");
    assert_eq!(pose(&mut ui, 60.0)[1].x, 1.5);
    ui.press("middle/inspector/property/Looks at/set/head/keyed")
        .unwrap();
    assert_eq!(camera_keys(&mut ui, CameraPart::Target).len(), 1);
    ui.run(&format!(
        "drag timeline {} {}",
        at(60.0, 0.0),
        at(90.0, 0.0)
    ))
    .unwrap();
    ui.press("transport/ease/Steady").unwrap();
    let keys = camera_keys(&mut ui, CameraPart::Position);
    assert_eq!(keys, [(0, Ease::Smooth), (90, Ease::Linear)]);
    // An object has a third row, the camera doesn't.
    ui.drag_on("timeline", &[at_point(0.0, 2.0)]).unwrap();
    ui.drag_on("timeline", &[at_point(90.0, 0.0)]).unwrap();
    ui.key("delete").unwrap();
    assert_eq!(camera_keys(&mut ui, CameraPart::Position).len(), 1);
    ui.key("delete").unwrap();
    assert!(ui.screen().document().camera().is_none());
    assert_eq!(ui.screen().document().objects().len(), 1);
}

#[test]
fn looking_through_the_camera_shows_the_whole_video() {
    let mut ui = filmed();
    let own = view(&mut ui).camera;
    ui.drag_on("timeline", &[at_point(30.0, 1.0)]).unwrap();
    assert_eq!(view(&mut ui).camera, own, "scrubbing leaves the view alone");
    ui.press(&format!("{CAMERA}/through")).unwrap();
    let shown = view(&mut ui);
    let [eye, _] = pose(&mut ui, 30.0);
    assert!(shown.camera.eye().distance(eye) < 1e-4);
    // The video is wider than the viewport, so all of its width is there: a
    // point on its edge is on the viewport's.
    let film = ui.screen().document().camera().unwrap().at(30.0);
    let (from, way) = film.ray([1.0, 0.5], 1920.0 / 1080.0);
    let edge = shown.project(from + way * 5.0).unwrap();
    let [width, height] = shown.size;
    assert!((edge[0] - width).abs() < 0.1, "{edge:?}");
    assert!((edge[1] - height / 2.0).abs() < 0.1, "{edge:?}");

    // What is clicked is what is seen.
    let cube = object(&mut ui, 0).position.at(30.0);
    let on_cube = shown.project(cube).unwrap();
    ui.drag_on("middle/center/viewport", &[on_cube]).unwrap();
    ui.run("expect middle/inspector/object/name Cube").unwrap();
    let tip = tip(&mut ui, Tool::Move, 1);
    drag(&mut ui, tip, [0.0, -30.0]);
    let moved = object(&mut ui, 0).position.at(30.0) - cube;
    assert!(moved.y > 0.0 && moved.x == 0.0, "{moved}");
    assert_eq!(view(&mut ui).camera, shown.camera, "still looking through");

    ui.press("transport/play").unwrap();
    ui.wait(300);
    ui.press("transport/play").unwrap();
    assert_ne!(view(&mut ui).camera.eye(), shown.camera.eye());

    // Turning goes on from there, and leaves the camera where it was.
    let document = ui.screen().document().clone();
    let last = view(&mut ui).camera;
    drag(&mut ui, [20.0, 20.0], [40.0, 0.0]);
    let now = view(&mut ui).camera;
    assert!((now.yaw - last.yaw + 0.32).abs() < 1e-4, "{now:?} {last:?}");
    assert_eq!((now.target, now.fit), (last.target, 0.0));
    assert_eq!(ui.screen().document(), &document);

    ui.press("middle/scene/objects/all/Camera/pick").unwrap();
    ui.press(&format!("{CAMERA}/through")).unwrap();
    ui.press(&format!("{CAMERA}/remove")).unwrap();
    assert_eq!(view(&mut ui).camera, now, "back to the editor's own view");
    ui.press("toolbar/undo").unwrap();
    assert_eq!(view(&mut ui).camera, now);
}

#[test]
fn the_video_panel_says_what_films() {
    let mut ui = editor();
    let note = "expect middle/inspector/video/film/does";
    ui.press("toolbar/right/share").unwrap();
    ui.run(&format!("{note} What the view shows")).unwrap();
    ui.press("middle/scene/objects/all/Camera/pick").unwrap();
    ui.press(&format!("{CAMERA}/place")).unwrap();
    ui.press("toolbar/right/share").unwrap();
    ui.run(&format!("{note} What the camera films")).unwrap();
}

#[test]
fn every_shape_can_be_added_picked_and_drawn_on() {
    let mut ui = editor();
    for shape in ["Sphere", "Cylinder", "Plane", "Sphere", "Plane"] {
        add(&mut ui, shape);
    }
    let objects = ui.screen().document().objects().to_vec();
    let names: Vec<_> = objects.iter().map(|o| o.name.as_str()).collect();
    let want = ["Cube", "Sphere", "Cylinder", "Plane", "Sphere 2", "Plane 2"];
    assert_eq!(names, want);
    let at = |i: usize| objects[i].position.at(0.0);
    assert!(at(3).y > 0.0 && at(5).y > at(3).y, "planes don't flicker");
    for i in [0, 1, 2] {
        let apart = (at(i) - at(4)).with_y(0.0).abs().max_element();
        assert!(apart >= 1.0, "nor do others meet");
    }
    ui.press("middle/scene/objects/list/6/name").unwrap();
    ui.press("middle/center/tools/tool/Size").unwrap();
    let plane = placed(&mut ui, 5);
    let gizmo = Gizmo::new(Tool::Scale, &plane, view(&mut ui));
    let tip = *gizmo.lines()[0].last().unwrap();
    drag(&mut ui, tip, [30.0, 10.0]);
    let scale = object(&mut ui, 5).scale.at(0.0);
    assert!(
        scale.x != 3.0 && scale.y == 1.0 && scale.z == 3.0,
        "{scale}"
    );

    // From behind, a stroke across a ball goes over where its drawing meets.
    let mut ui = editor();
    ui.key("delete").unwrap();
    add(&mut ui, "Sphere");
    ui.press("middle/center/tools/tool/Draw").unwrap();
    let turn = std::f32::consts::PI - view(&mut ui).camera.yaw;
    drag(&mut ui, [20.0, 300.0], [-turn / 0.008, 0.0]);
    let ball = placed(&mut ui, 0).cube.position;
    let [x, y] = view(&mut ui).project(ball).unwrap();
    drag(&mut ui, [x + 40.0, y], [-80.0, 0.0]);
    let ball = object(&mut ui, 0);
    assert_eq!(ball.shape, Shape::Sphere);
    let points = &ball.drawings[&Face::Front].inks()[0].points;
    assert_eq!(points.len(), 3);
    let steps = points.windows(2).map(|p| p[1][0] - p[0][0]);
    assert!(steps.clone().all(|s| s.abs() < 100.0), "{points:?}");
    let edge = |x: f32| (x / 800.0).floor();
    assert_ne!(edge(points[0][0]), edge(points[2][0]), "{points:?}");
}

#[test]
fn an_animation_in_a_models_file_is_added_at_the_playhead() {
    let folder = std::env::temp_dir().join(format!("rndr-motion-clip-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("Ann.glb");
    std::fs::write(&path, person::glb()).unwrap();
    let mut editor = Editor::default();
    editor.import(&path);
    std::fs::remove_dir_all(&folder).unwrap();
    let mut ui = open(editor);
    ui.run("expect toolbar/message/status Ann came with an animation")
        .unwrap();
    animate(&mut ui);
    let clips = "middle/inspector/object/clips";
    ui.run(&format!("expect {clips}/clip/0/name Wave · 1.0 s"))
        .unwrap();
    let start = ui.screen().document().clone();
    let keys = |ui: &mut Ui| -> Vec<u32> {
        let track = &ui.screen().document().objects()[1].position;
        track.keys().iter().map(|key| key.frame).collect()
    };
    ui.key("right").unwrap();
    ui.key("home").unwrap();
    ui.press(&format!("{clips}/clip/0/add/once")).unwrap();
    assert_eq!(keys(&mut ui), [0, 30]);
    ui.press("toolbar/undo").unwrap();
    assert_eq!(ui.screen().document(), &start);
    ui.press(&format!("{clips}/clip/0/add/repeat")).unwrap();
    assert_eq!(keys(&mut ui).last(), Some(&120));
    // The list is for the whole of it.
    ui.press("middle/scene/objects/list/2/unfold").unwrap();
    ui.press("middle/scene/objects/list/3/name").unwrap();
    ui.run(&format!("gone {clips}")).unwrap();

    // More of them come from another file.
    ui.press("middle/scene/objects/list/2/name").unwrap();
    ui.run(&format!("expect {clips}/head/borrow From a file"))
        .unwrap();
    let id = ui.screen().document().objects()[1].id();
    let count = ui.screen().document().clips(id).len();
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("Hello.glb");
    std::fs::write(&path, person::moves(false)).unwrap();
    rndr_kit::update(ui.app().world_mut(), |e: &mut Editor| e.borrow(id, &path));
    std::fs::remove_dir_all(&folder).unwrap();
    ui.frame();
    ui.run("expect toolbar/message/status Got an animation from Hello")
        .unwrap();
    ui.run(&format!("expect {clips}/clip/{count}/name Hello"))
        .unwrap();
}

#[test]
fn animations_are_moved_trimmed_and_blended_in_the_timeline() {
    let folder = std::env::temp_dir().join(format!("rndr-motion-block-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("Ann.glb");
    std::fs::write(&path, person::glb()).unwrap();
    let mut editor = Editor::default();
    editor.import(&path);
    std::fs::remove_dir_all(&folder).unwrap();
    let mut ui = open(editor);
    animate(&mut ui);
    let id = ui.screen().document().objects()[1].id();
    let blocks = |ui: &mut Ui| -> Vec<(u32, u32, u32)> {
        let blocks = ui.screen().document().blocks(id).iter();
        blocks.map(|b| (b.frame, b.end(), b.skip)).collect()
    };
    let once = "middle/inspector/object/clips/clip/0/add/once";
    ui.press(once).unwrap();
    assert_eq!(blocks(&mut ui), [(0, 30, 0)]);
    let plain = ui.screen().document().clone();

    // They are in the row of the character.
    let drag = |ui: &mut Ui, from: f32, to: f32| {
        ui.drag_on("timeline", &[at_point(from, 0.0), at_point(to, 0.0)])
            .unwrap();
    };
    drag(&mut ui, 15.0, 55.0);
    assert_eq!(blocks(&mut ui), [(40, 70, 0)]);
    drag(&mut ui, 70.0, 100.0);
    assert_eq!(blocks(&mut ui), [(40, 100, 0)], "it goes round twice");
    drag(&mut ui, 40.0, 50.0);
    assert_eq!(blocks(&mut ui), [(50, 100, 10)]);
    drag(&mut ui, 50.0, 0.0);
    assert_eq!(blocks(&mut ui), [(40, 100, 0)], "there is no more of it");

    // Another one at the start, pulled over it.
    ui.press(once).unwrap();
    assert_eq!(blocks(&mut ui), [(0, 30, 0), (40, 100, 0)]);
    drag(&mut ui, 15.0, 35.0);
    assert_eq!(blocks(&mut ui), [(20, 50, 0), (40, 100, 0)]);
    ui.press("toolbar/undo").unwrap();
    assert_eq!(blocks(&mut ui), [(0, 30, 0), (40, 100, 0)], "one step");

    // Delete takes the one that was clicked, and not the character.
    ui.drag_on("timeline", &[at_point(80.0, 0.0)]).unwrap();
    ui.key("delete").unwrap();
    assert_eq!(blocks(&mut ui), [(0, 30, 0)]);
    let bones = |document: &rndr_motion::Document| -> Vec<_> {
        let bones = document.objects().iter();
        bones
            .map(|o| Property::ALL.map(|p| o.track(p).clone()))
            .collect()
    };
    assert_eq!(bones(ui.screen().document()), bones(&plain));
    ui.drag_on("timeline", &[at_point(10.0, 0.0)]).unwrap();
    ui.press("transport/block").unwrap();
    assert!(blocks(&mut ui).is_empty());
    ui.run("gone transport/block").unwrap();
    assert!(ui.screen().document().object(id).is_some());
}

#[test]
fn a_sound_is_moved_trimmed_and_made_quieter() {
    let folder = std::env::temp_dir().join(format!("rndr-motion-sound-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("Beep.mp3");
    std::fs::write(
        &path,
        include_bytes!("../../rndr_motion/tests/beep.mp3").as_slice(),
    )
    .unwrap();
    let broken = folder.join("Broken.wav");
    std::fs::write(&broken, "nothing").unwrap();
    let mut ui = open(Editor::open(&folder.join("a.motion.json")).unwrap());
    animate(&mut ui);
    ui.press("transport/start").unwrap();
    for _ in 0..30 {
        ui.key("right").unwrap();
    }
    let add = |ui: &mut Ui, path: &std::path::Path| {
        rndr_kit::update(ui.app().world_mut(), |e: &mut Editor| e.add_sound(path));
        ui.frame();
    };
    // Where it starts and ends, and how much of it is left out, in frames.
    let place = |ui: &mut Ui| {
        let document = ui.screen().document();
        document.sound().map(|sound| {
            let cue = sound.cue();
            [cue.start, cue.end(), cue.skip].map(|s| (s * 30.0).round())
        })
    };
    add(&mut ui, &broken);
    ui.run("expect toolbar/message/status Can't use Broken")
        .unwrap();
    assert_eq!(place(&mut ui), None);
    ui.press("transport/sound").unwrap();
    add(&mut ui, &path);
    ui.run("gone transport/sound").unwrap();
    assert_eq!(place(&mut ui), Some([30.0, 45.0, 0.0]));

    // Its row is under that of the cube.
    let drag = |ui: &mut Ui, from: f32, to: f32| {
        ui.drag_on("timeline", &[at_point(from, 1.0), at_point(to, 1.0)])
            .unwrap();
    };
    drag(&mut ui, 38.0, 68.0);
    assert_eq!(place(&mut ui), Some([60.0, 75.0, 0.0]));
    drag(&mut ui, 60.0, 64.0);
    drag(&mut ui, 75.0, 72.0);
    assert_eq!(place(&mut ui), Some([64.0, 72.0, 4.0]));
    ui.press("toolbar/undo").unwrap();
    ui.press("toolbar/undo").unwrap();
    assert_eq!(place(&mut ui), Some([60.0, 75.0, 0.0]), "a step each");
    drag(&mut ui, 68.0, 115.0);
    ui.run("expect toolbar/message/status cut at its end")
        .unwrap();
    assert_eq!(place(&mut ui), Some([107.0, 122.0, 0.0]));

    fill(&mut ui, "transport/volume/value", "300");
    ui.run("expect toolbar/message/status 0 to 200").unwrap();
    fill(&mut ui, "transport/volume/value", "50");
    let volume = |ui: &mut Ui| ui.screen().document().sound().unwrap().cue().volume;
    assert_eq!(volume(&mut ui), 0.5);

    ui.key("mod+s").unwrap();
    let saved = Editor::open(&folder.join("a.motion.json")).unwrap();
    assert_eq!(saved.document(), ui.screen().document());
    std::fs::remove_dir_all(&folder).unwrap();

    // Only what was clicked last is deleted.
    ui.drag_on("timeline", &[at_point(20.0, 1.0)]).unwrap();
    ui.run("gone transport/volume").unwrap();
    ui.drag_on("timeline", &[at_point(110.0, 1.0)]).unwrap();
    ui.key("delete").unwrap();
    assert_eq!(place(&mut ui), None);
    assert_eq!(ui.screen().document().objects().len(), 1);
    ui.press("toolbar/undo").unwrap();
    ui.drag_on("timeline", &[at_point(110.0, 1.0)]).unwrap();
    ui.press("transport/volume/remove").unwrap();
    ui.run("expect transport/sound Add sound").unwrap();
}

#[test]
fn a_sky_is_picked_and_changed_and_the_light_goes_with_it() {
    let mut ui = editor();
    let first = ui.screen().document().clone();
    ui.press("middle/scene/objects/all/Sky and light/pick")
        .unwrap();
    ui.run("gone middle/inspector/air").unwrap();
    ui.press("middle/inspector/sky/rows/0/kind/Sunset").unwrap();
    let document = ui.screen().document();
    assert_eq!(document.sky(), Some(Sky::new(SkyKind::Sunset)));
    assert_eq!(document.light(), SkyKind::Sunset.light());
    ui.run("gone middle/inspector/light/reset").unwrap();
    ui.press("middle/inspector/light/more").unwrap();
    fill(
        &mut ui,
        "middle/inspector/air/color/Horizon color/value",
        "#ff0000",
    );
    fill(&mut ui, "middle/inspector/air/fog/head/value", "60");
    let sky = ui.screen().document().sky().unwrap();
    assert_eq!((sky.horizon, sky.fog), (Color::rgb(1.0, 0.0, 0.0), 0.6));
    fill(&mut ui, "middle/inspector/air/fog/head/value", "160");
    ui.run("expect toolbar/message/status 0 to 100").unwrap();
    for _ in 0..3 {
        ui.key("mod+z").unwrap();
    }
    assert_eq!(ui.screen().document(), &first);
}

#[test]
fn an_object_gets_a_look_and_loses_it_again() {
    let mut ui = editor();
    let look = |ui: &mut Ui| object(ui, 0).look;
    assert_eq!(look(&mut ui), None);
    ui.run("gone middle/inspector/look/head/reset").unwrap();
    let amount = |name: &str| format!("middle/inspector/look/number/{name}/set/head/value");
    fill(&mut ui, &amount("Glow"), "40");
    fill(&mut ui, &amount("See-through"), "75%");
    let set = look(&mut ui).unwrap();
    assert_eq!((set.glow, set.opacity, set.shine), (0.4, 0.25, 0.0));
    fill(&mut ui, &amount("Shine"), "-5");
    ui.run("expect toolbar/message/status 0 to 100").unwrap();
    assert_eq!(look(&mut ui), Some(set));
    ui.key("escape").unwrap();
    ui.press("middle/inspector/look/head/reset").unwrap();
    assert_eq!(look(&mut ui), None);

    // A drag of the slider is one step.
    ui.drag_on(
        "middle/inspector/look/number/Glow/set/slider",
        &[[10.0, 16.0], [60.0, 16.0], [120.0, 16.0]],
    )
    .unwrap();
    assert!(look(&mut ui).unwrap().glow > 0.1);
    ui.key("mod+z").unwrap();
    assert_eq!(look(&mut ui), None);

    // It is for all that is selected.
    ui.key("mod+d").unwrap();
    ui.key("mod+a").unwrap();
    fill(&mut ui, &amount("Shine"), "60");
    assert!([0, 1]
        .iter()
        .all(|at| object(&mut ui, *at).look.unwrap().shine == 0.6));

    // Wave 1 PBR sliders (Metallic, Roughness, Clearcoat) edit the Look cleanly.
    fill(&mut ui, &amount("Metallic"), "85");
    fill(&mut ui, &amount("Roughness"), "20");
    fill(&mut ui, &amount("Clearcoat"), "50");
    let pbr = object(&mut ui, 0).look.unwrap();
    assert!((pbr.metallic - 0.85).abs() < 1e-4);
    assert_eq!(pbr.roughness, Some(0.2));
    assert!((pbr.clearcoat - 0.5).abs() < 1e-4);

    // Cycling the viewport shading mode updates the rendered Scene3d::view_mode.
    assert_eq!(
        ui.screen().shown().lock().unwrap().view_mode,
        rndr_motion::ViewMode::Lit
    );
    ui.press("middle/center/tools/rest/view_mode").unwrap();
    assert_eq!(
        ui.screen().shown().lock().unwrap().view_mode,
        rndr_motion::ViewMode::Unlit
    );
    ui.press("middle/center/tools/rest/view_mode").unwrap();
    assert_eq!(
        ui.screen().shown().lock().unwrap().view_mode,
        rndr_motion::ViewMode::Clay
    );

    // Wave 2 viewport environment toggles (SSR, Fog, Terrain) update Scene3d cleanly.
    assert_eq!(ui.screen().shown().lock().unwrap().ssr_strength, 0.0);
    assert!(ui.screen().shown().lock().unwrap().fog.is_none());
    assert!(ui.screen().shown().lock().unwrap().terrain.is_none());
    ui.press("middle/center/tools/rest/ssr").unwrap();
    ui.press("middle/center/tools/rest/fog").unwrap();
    ui.press("middle/center/tools/rest/terrain").unwrap();
    {
        let shown = ui.screen().shown();
        let scene = shown.lock().unwrap();
        assert!(scene.ssr_strength > 0.5);
        assert!(scene.fog.is_some());
        assert!(scene.terrain.as_ref().is_some_and(|t| t.foliage.is_some()));
        assert!(scene.post.is_neutral());
    }
    ui.press("middle/center/tools/rest/post").unwrap();
    assert!(!ui.screen().shown().lock().unwrap().post.is_neutral());
    ui.press("middle/center/tools/rest/post").unwrap();
    assert!(ui.screen().shown().lock().unwrap().post.dof_aperture > 0.5);

    // Wave 5 procedural material preset and local lighting rig toolbar controls.
    assert!(ui.screen().shown().lock().unwrap().lights.is_empty());
    ui.press("middle/center/tools/rest/lights").unwrap();
    assert!(!ui.screen().shown().lock().unwrap().lights.is_empty());
    assert!(ui.screen().shown().lock().unwrap().cubes[0]
        .surface_paint
        .is_empty());
    ui.press("middle/center/tools/rest/material").unwrap();
    assert_eq!(
        ui.screen().shown().lock().unwrap().cubes[0]
            .surface_paint
            .len(),
        6
    );
}

#[test]
fn material_and_lights_toolbar_persist_undo_expand_figures_and_disable_on_models() {
    let mut ui = editor();

    // Lighting rig button persists in Document, updates label, and undoes cleanly.
    assert!(ui.screen().document().lights().is_empty());
    ui.press("middle/center/tools/rest/lights").unwrap();
    ui.run("expect middle/center/tools/rest/lights 3-Point")
        .unwrap();
    assert_eq!(ui.screen().document().lights().len(), 3);
    ui.key("mod+z").unwrap();
    ui.run("expect middle/center/tools/rest/lights Sun")
        .unwrap();
    assert!(ui.screen().document().lights().is_empty());

    // Material button persists in Document and undoes cleanly.
    ui.press("middle/center/tools/rest/material").unwrap();
    ui.run("expect middle/center/tools/rest/material Brick")
        .unwrap();
    assert_eq!(object(&mut ui, 0).material, MaterialPreset::BrickWall);
    ui.key("mod+z").unwrap();
    ui.run("expect middle/center/tools/rest/material Bare")
        .unwrap();
    assert_eq!(object(&mut ui, 0).material, MaterialPreset::None);

    // Folded multi-part figure applies material to every part and undoes in one step.
    add(&mut ui, "Figure");
    assert_eq!(ui.screen().document().objects().len(), 16);
    ui.press("middle/center/tools/rest/material").unwrap();
    for index in 1..16 {
        assert_eq!(
            object(&mut ui, index).material,
            MaterialPreset::BrickWall,
            "every part of folded figure should receive material"
        );
    }
    ui.key("mod+z").unwrap();
    for index in 1..16 {
        assert_eq!(object(&mut ui, index).material, MaterialPreset::None);
    }

    // Skinned character (all bones) disables the Material button; selecting Cube re-enables it.
    let folder = std::env::temp_dir().join(format!("rndr-motion-mat-model-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("Ann.glb");
    std::fs::write(&path, person::glb()).unwrap();
    let mut editor = Editor::default();
    editor.import(&path);
    std::fs::remove_dir_all(&folder).unwrap();

    let mut ui = open(editor);
    ui.run("expect middle/inspector/object/name Ann").unwrap();
    ui.run("expect middle/center/tools/rest/material disabled")
        .unwrap();
    assert!(ui.press("middle/center/tools/rest/material").is_err());

    ui.press("middle/scene/objects/list/1/name").unwrap();
    ui.press("middle/center/tools/rest/material").unwrap();
    assert_eq!(object(&mut ui, 0).material, MaterialPreset::BrickWall);
}
