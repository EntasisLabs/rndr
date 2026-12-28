//! The face of a character in the editor, without a window.

use rndr_core::{Input, Rect};
use rndr_kit::Harness;
use rndr_motion::glam;
use rndr_motion::{Document, ObjectId};
use rndr_motion_ui::Editor;

#[path = "../../rndr_motion/tests/person/mod.rs"]
mod person;

type Ui = Harness<Editor>;

/// An editor with that file imported, and its character selected.
fn open(file: Vec<u8>) -> (Ui, ObjectId) {
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let count = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let folder = format!("rndr-motion-face-{}-{count}", std::process::id());
    let folder = std::env::temp_dir().join(folder);
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("Ann.glb");
    std::fs::write(&path, file).unwrap();
    let mut editor = Editor::default();
    editor.import(&path);
    std::fs::remove_dir_all(&folder).unwrap();
    let mut ui = Harness::build(editor, (1240.0, 780.0), |_| {});
    rndr_motion_ui::install(ui.app());
    ui.frame();
    let id = ui.screen().document().objects()[1].id();
    (ui, id)
}

fn rect(ui: &mut Ui, path: &str) -> Rect {
    let world = ui.app().world();
    let entity = rndr_kit::entity::<Editor>(world, path).expect(path);
    *world.get::<Rect>(entity).unwrap()
}

/// How strong the shapes are on a frame.
fn weights(document: &Document, id: ObjectId, frame: f32) -> Vec<f32> {
    let shapes = 0..document.morphs(id).len();
    let weight = |shape| document.morph(id, shape).unwrap().at(frame).x;
    shapes.map(weight).collect()
}

const SMILE: &str = "middle/inspector/object/face/shape/0";

/// Press the slider of the smile at its left, and go on to its right end.
fn smile(ui: &mut Ui) {
    let slider = format!("{SMILE}/set/slider");
    let wide = rect(ui, &slider).w;
    let points = [0.1, 0.4, 0.7, 1.5].map(|along| [wide * along, 16.0]);
    ui.drag_on(&slider, &points).unwrap();
}

#[test]
fn a_face_smiles_with_a_slider() {
    let (mut ui, id) = open(person::face::glb());
    let start = ui.screen().document().clone();
    assert_eq!(weights(&start, id, 0.0), [0.0, 0.25, 0.0]);
    smile(&mut ui);
    let document = ui.screen().document().clone();
    assert_eq!(weights(&document, id, 0.0), [1.0, 0.25, 0.0]);
    assert!(document.morph(id, 0).unwrap().keys().is_empty());
    // What is on screen smiles too.
    let shown = ui.screen().shown().lock().unwrap().clone();
    assert_eq!(shown.skins[0].morphs, [1.0, 0.25, 0.0]);
    ui.press("toolbar/undo").unwrap();
    assert_eq!(ui.screen().document(), &start, "one step");
    ui.press("toolbar/redo").unwrap();
    assert_eq!(ui.screen().document(), &document);

    // The number says the same, and can be typed.
    let amount = format!("{SMILE}/head/value");
    ui.run(&format!("expect {amount} value=\"1\"")).unwrap();
    let mut fill = |text: &str| {
        ui.type_text(&amount, "").unwrap();
        ui.key("ctrl+a").unwrap();
        ui.type_text(&amount, text).unwrap();
        ui.key("enter").unwrap();
        weights(ui.screen().document(), id, 0.0)[0]
    };
    assert_eq!(fill("0.4"), 0.4);
    assert_eq!(fill("7"), 0.4);
    ui.run("expect toolbar/message/status A shape of a face goes from 0 to 1")
        .unwrap();

    // Only the whole character has a face.
    ui.press("middle/scene/objects/list/2/unfold").unwrap();
    ui.press("middle/scene/objects/list/3/name").unwrap();
    ui.run("gone middle/inspector/object/face").unwrap();
}

#[test]
fn escape_gives_a_drag_up() {
    let (mut ui, id) = open(person::face::glb());
    let start = ui.screen().document().clone();
    let slider = format!("{SMILE}/set/slider");
    let at = rect(&mut ui, &slider);
    let step = |ui: &mut Ui, along: f32, pressed: bool, down: bool| {
        let input = ui.app().world_mut().resource_mut::<Input>().unwrap();
        input.pointer.position = [at.x + at.w * along, at.y + at.h / 2.0];
        input.pointer.press_at = pressed.then_some(input.pointer.position);
        input.pointer.pressed = pressed;
        input.pointer.down = down;
        input.pointer.released = !down;
        ui.frame();
    };
    step(&mut ui, 0.3, true, true);
    step(&mut ui, 0.6, false, true);
    assert!(weights(ui.screen().document(), id, 0.0)[0] > 0.5);
    ui.key("escape").unwrap();
    assert_eq!(ui.screen().document(), &start);
    step(&mut ui, 0.8, false, true);
    assert_eq!(ui.screen().document(), &start, "it is still held");
    step(&mut ui, 0.8, false, false);
    // The next one is a new one.
    smile(&mut ui);
    assert_eq!(weights(ui.screen().document(), id, 0.0)[0], 1.0);
}

#[test]
fn a_shape_has_keys_in_the_timeline() {
    let (mut ui, id) = open(person::face::glb());
    ui.press("toolbar/work/animate").unwrap();
    let keys = |ui: &mut Ui| -> Vec<u32> {
        let track = ui.screen().document().morph(id, 0).unwrap();
        track.keys().iter().map(|key| key.frame).collect()
    };
    // Picking it shows its row, and a key can be added.
    ui.press(&format!("{SMILE}/head/name")).unwrap();
    ui.run(&format!("expect {SMILE}/set/keyed Hold it here"))
        .unwrap();
    ui.press(&format!("{SMILE}/set/keyed")).unwrap();
    ui.run(&format!("expect {SMILE}/set/keyed Let go of it here"))
        .unwrap();
    for _ in 0..20 {
        ui.key("right").unwrap();
    }
    // As with anything else, what has keys gets another.
    smile(&mut ui);
    assert_eq!(keys(&mut ui), [0, 20]);
    assert_eq!(weights(ui.screen().document(), id, 10.0)[0], 0.5);

    // Its keys are dragged under those of the character, with 120 frames after the
    // names.
    let wide = rect(&mut ui, "timeline").w - 124.0 - 34.0;
    let at = |frame: f32| [124.0 + wide * frame / 120.0, 65.0];
    ui.drag_on("timeline", &[at(20.0), at(50.0)]).unwrap();
    assert_eq!(keys(&mut ui), [0, 50]);
    ui.run("expect transport/ease/Smooth").unwrap();
    ui.press("toolbar/undo").unwrap();
    assert_eq!(keys(&mut ui), [0, 20]);
    ui.drag_on("timeline", &[at(20.0)]).unwrap();
    // Without it there is no such row.
    ui.press(&format!("{SMILE}/head/name")).unwrap();
    ui.drag_on("timeline", &[at(20.0), at(50.0)]).unwrap();
    assert_eq!(keys(&mut ui), [0, 20]);
    ui.drag_on("timeline", &[at(20.0)]).unwrap();
    ui.press(&format!("{SMILE}/head/name")).unwrap();
    ui.key("k").unwrap();
    let blink = ui.screen().document().morph(id, 1).unwrap();
    assert_eq!(blink.keys().len(), 1, "a key for everything is one for it");
    ui.press(&format!("{SMILE}/set/keyed")).unwrap();
    assert_eq!(keys(&mut ui), [0]);
}

#[test]
fn a_shape_is_found_among_many() {
    let mut parts = person::face::parts();
    let part = &mut parts.json["meshes"][0]["primitives"][0];
    let [smile, rest] = [0, 2].map(|at| part["targets"][at].clone());
    let mut targets = vec![smile; 52];
    targets.push(rest);
    part["targets"] = targets.into();
    let names = |at: usize| match at {
        17 => "jawOpen".to_owned(),
        18 => "jawLeft".to_owned(),
        _ => format!("mouth_{at}"),
    };
    let names: Vec<String> = (0..53).map(names).collect();
    parts.json["meshes"][0]["extras"]["targetNames"] = names.into();
    let (mut ui, id) = open(parts.write());
    let shape = |at: usize| format!("middle/inspector/object/face/shape/{at}");
    ui.run(&format!("expect {} jawOpen", shape(17) + "/head/name"))
        .unwrap();

    // There are too many to see, and the wheel gets to the others.
    let last = shape(51);
    let before = rect(&mut ui, &last).y;
    assert!(before > 780.0);
    let slider = rect(&mut ui, &format!("{}/set/slider", shape(0)));
    let input = ui.app().world_mut().resource_mut::<Input>().unwrap();
    input.pointer.position = [slider.x + 20.0, slider.y - 16.0];
    input.scroll = [0.0, -300.0];
    ui.wait(400);
    assert!(rect(&mut ui, &last).y < before - 200.0);

    ui.type_text("middle/inspector/object/face/find", "JAW")
        .unwrap();
    ui.run(&format!("gone {}", shape(0))).unwrap();
    ui.run(&format!("expect {}", shape(17))).unwrap();
    ui.wait(400);
    let slider = format!("{}/set/slider", shape(18));
    assert!((0.0..700.0).contains(&rect(&mut ui, &slider).y));
    let wide = rect(&mut ui, &slider).w;
    ui.drag_on(&slider, &[[wide * 0.5, 16.0], [wide * 2.0, 16.0]])
        .unwrap();
    assert_eq!(weights(ui.screen().document(), id, 0.0)[18], 1.0);
    ui.type_text("middle/inspector/object/face/find", " none")
        .unwrap();
    ui.run("expect middle/inspector/object/face/none").unwrap();
}

#[test]
fn an_animation_that_only_talks_is_added() {
    let (mut ui, id) = open(person::face::glb());
    ui.press("toolbar/work/animate").unwrap();
    let clips = "middle/inspector/object/clips";
    ui.run(&format!("expect {clips}/clip/1/name Talk")).unwrap();
    ui.press(&format!("{clips}/clip/1/add/once")).unwrap();
    let talking = weights(ui.screen().document(), id, 15.0);
    assert!((talking[0] - 1.0).abs() < 0.02);
    assert_eq!(ui.screen().document().blocks(id).len(), 1);
}
