//! Making a scene from nothing, the way someone would who has never made one.

use rndr_core::{send, take_file_dialog, Color, FileChosen, FileDialogKind, FileDrop, Input, Rect};
use rndr_kit::Harness;
use rndr_motion::glam::{self, Vec3};
use rndr_motion::{Edit, Gizmo, Object, Project, Property, Role, Tool, View};
use rndr_motion_ui::Editor;

#[path = "../../rndr_motion/tests/person/mod.rs"]
mod person;

type Ui = Harness<Editor>;

const VIEW: &str = "middle/center/viewport";
const LIBRARY: &str = "middle/scene/library/all";
const LIST: &str = "middle/scene/objects/list";

fn open(editor: Editor) -> Ui {
    let mut ui = Harness::build(editor, (1240.0, 780.0), |_| {});
    rndr_motion_ui::install(ui.app());
    ui.frame();
    ui
}

fn begin(name: &str) -> Ui {
    let mut ui = open(Editor::welcome());
    let row = usize::from(name == "Blank");
    ui.press(&format!("cards/row/{row}/card/{name}/begin"))
        .unwrap();
    ui.run("gone cards").unwrap();
    ui
}

fn rect(ui: &mut Ui, path: &str) -> Rect {
    let world = ui.app().world();
    let entity = rndr_kit::entity::<Editor>(world, path).expect(path);
    *world.get::<Rect>(entity).unwrap()
}

fn view(ui: &mut Ui) -> View {
    let camera = ui.screen().shown().lock().unwrap().camera;
    let all = rect(ui, VIEW);
    let size = [all.w, all.h];
    View { camera, size }
}

fn find(ui: &Ui, name: &str) -> Object {
    let mut all = ui.screen().document().objects().iter();
    all.find(|o| o.name == name).expect(name).clone()
}

/// Where something is, and how large it is with its parts.
fn sides(ui: &Ui, name: &str, frame: f32) -> [Vec3; 2] {
    let ids = [find(ui, name).id()];
    ui.screen().document().bounds(&ids, frame).unwrap()
}

fn frames(object: &Object, property: Property) -> Vec<u32> {
    let keys = object.track(property).keys().iter();
    keys.map(|key| key.frame).collect()
}

fn select(ui: &mut Ui, name: &str) {
    let id = find(ui, name).id();
    ui.press(&format!("{LIST}/{}/name", id.0)).unwrap();
}

/// Pull a picture of the library to where `to` is in the scene, or out to `beside`.
fn pull(ui: &mut Ui, tile: &str, to: Result<Vec3, [f32; 2]>) {
    let picture = format!("{LIBRARY}/rows/{tile}/tile/picture");
    let from = rect(ui, &picture);
    let all = rect(ui, VIEW);
    let to = match to {
        Ok(place) => {
            let [x, y] = view(ui).project(place).unwrap();
            [all.x + x, all.y + y]
        }
        Err(at) => at,
    };
    let [x, y] = [to[0] - from.x, to[1] - from.y];
    let points = [[20.0, 20.0], [40.0, 24.0], [x, y], [x, y], [x, y]];
    ui.drag_on(&picture, &points).unwrap();
}

/// Go to a time by clicking the ruler.
fn go_to(ui: &mut Ui, frame: f32) {
    ui.drag_on("timeline", &[[on_line(frame), 10.0]]).unwrap();
}

fn on_line(frame: f32) -> f32 {
    124.0 + frame / 120.0 * (1240.0 - 124.0 - 34.0)
}

#[test]
fn a_picture_is_pulled_to_where_the_thing_belongs() {
    let mut ui = begin("Blank");
    let start = ui.screen().document().clone();
    let place = Vec3::new(-1.5, 0.1, 1.0);
    pull(&mut ui, "0/thing/Platform", Ok(place));
    let [low, high] = sides(&ui, "Platform", 0.0);
    let middle = (low + high) * 0.5;
    assert!(middle.with_y(0.0).distance(place.with_y(0.0)) < 0.5);
    assert!((low.y - 0.1).abs() < 1e-3, "it is on the floor: {low}");
    assert_eq!(
        ui.screen().selection(),
        [find(&ui, "Platform").id()],
        "and can be changed at once"
    );

    // Someone on top of it.
    ui.press(&format!("{LIBRARY}/sections/section/People"))
        .unwrap();
    // The pictures make room for the button above them.
    ui.run("wait 500").unwrap();
    pull(&mut ui, "0/thing/Player", Ok(middle.with_y(high.y)));
    let [feet, _] = sides(&ui, "Player", 0.0);
    assert!((feet.y - high.y).abs() < 0.02, "{feet} {high}");
    ui.key("mod+z").unwrap();
    ui.key("mod+z").unwrap();
    assert_eq!(ui.screen().document(), &start, "a step each");

    // Let go of beside the view, it isn't added.
    pull(&mut ui, "0/thing/Player", Err([100.0, 700.0]));
    assert_eq!(ui.screen().document(), &start);
    // A click is enough too.
    let picture = format!("{LIBRARY}/rows/0/thing/Enemy/tile/picture");
    ui.drag_on(&picture, &[[20.0, 20.0]]).unwrap();
    assert_eq!(find(&ui, "Enemy").role, Role::Enemy);
}

#[test]
fn things_are_slid_over_the_ground_by_hand() {
    let mut ui = begin("Adventure");
    let before = ui.screen().document().clone();
    let [low, high] = sides(&ui, "Player", 0.0);
    let chest = ((low + high) * 0.5).with_y(low.y + 1.2);
    let from = view(&mut ui).project(chest).unwrap();
    let camera = view(&mut ui).camera;
    let to = [from[0] + 90.0, from[1] - 20.0];
    ui.drag_on(VIEW, &[from, [from[0] + 40.0, from[1]], to])
        .unwrap();
    let [now, _] = sides(&ui, "Player", 0.0);
    assert!(now.distance(low) > 0.4 && (now.y - low.y).abs() < 1e-3);
    assert_eq!(view(&mut ui).camera, camera);
    assert_eq!(ui.screen().selection(), [find(&ui, "Player").id()]);
    ui.key("mod+z").unwrap();
    assert_eq!(ui.screen().document(), &before, "one step");

    // The arrows lie across someone who is selected, and only their tips count there.
    let id = find(&ui, "Player").id();
    let placed = ui.screen().document().placed(id, 0.0).unwrap();
    let up = Gizmo::new(Tool::Move, &placed, view(&mut ui)).lines()[1].clone();
    let [from, tip] = [up[0], up[1]];
    let from = [0, 1].map(|i| from[i] * 0.6 + tip[i] * 0.4);
    for (from, rises) in [(from, false), (tip, true)] {
        ui.drag_on(
            VIEW,
            &[from, [from[0], from[1] - 20.0], [from[0], from[1] - 40.0]],
        )
        .unwrap();
        let [now, _] = sides(&ui, "Player", 0.0);
        assert_eq!(now.y > low.y + 0.1, rises);
        assert!(rises || now.distance(low) > 0.4);
        ui.key("mod+z").unwrap();
        assert_eq!(ui.screen().document(), &before);
    }

    // The floor stays, and the view turns.
    let floor = view(&mut ui).project(Vec3::new(1.8, 0.1, 2.8)).unwrap();
    ui.drag_on(VIEW, &[floor, [floor[0] + 60.0, floor[1]]])
        .unwrap();
    assert_eq!(ui.screen().document(), &before);
    assert_ne!(view(&mut ui).camera, camera);
}

#[test]
fn animate_is_for_a_moment_and_build_for_good() {
    let mut ui = begin("Blank");
    ui.press(&format!("{LIBRARY}/sections/section/People"))
        .unwrap();
    ui.press(&format!("{LIBRARY}/rows/0/thing/Figure/tile/add"))
        .unwrap();
    let x = "middle/inspector/property/Position/set/axes/axis/X/value";
    let set = |ui: &mut Ui, text: &str| {
        ui.type_text(x, "").unwrap();
        ui.key("mod+a").unwrap();
        ui.type_text(x, text).unwrap();
        ui.key("enter").unwrap();
    };
    set(&mut ui, "0");
    ui.press("toolbar/work/animate").unwrap();
    ui.run("gone middle/scene/library").unwrap();
    go_to(&mut ui, 30.0);
    set(&mut ui, "2");
    // Where it was before is kept without asking for that.
    let at = |ui: &Ui, frame: f32| find(ui, "Figure").position.at(frame).x;
    assert_eq!([0.0, 30.0, 120.0].map(|f| at(&ui, f)), [0.0, 2.0, 2.0]);
    assert_eq!(frames(&find(&ui, "Figure"), Property::Position), [0, 30]);
    let head = find(&ui, "Head");
    assert_eq!(frames(&head, Property::Rotation), [0, 30], "the whole pose");

    // A moment is moved with all that belongs to it, and can go at a steady speed.
    let row = 39.0;
    ui.drag_on("timeline", &[[on_line(30.0), row], [on_line(60.0), row]])
        .unwrap();
    for (name, property) in [("Figure", Property::Position), ("Head", Property::Rotation)] {
        assert_eq!(frames(&find(&ui, name), property), [0, 60]);
    }
    ui.press("transport/ease/Steady").unwrap();
    ui.drag_on("timeline", &[[on_line(0.0), row]]).unwrap();
    ui.press("transport/ease/Steady").unwrap();
    assert!((at(&ui, 15.0) - 0.5).abs() < 1e-4);

    // In Build all of it goes along.
    ui.press("toolbar/work/build").unwrap();
    ui.run("gone timeline\ngone transport").unwrap();
    let before = [0.0, 60.0].map(|f| at(&ui, f));
    let was = at(&ui, 0.0);
    set(&mut ui, "-1");
    let after = [0.0, 60.0].map(|f| at(&ui, f));
    assert!((after[0] - before[0] + 1.0 + was).abs() < 1e-4);
    assert!((after[1] - after[0] - 2.0).abs() < 1e-4, "{after:?}");

    // One key takes the whole moment away.
    ui.press("toolbar/work/animate").unwrap();
    ui.drag_on("timeline", &[[on_line(60.0), row]]).unwrap();
    ui.key("delete").unwrap();
    assert_eq!(frames(&find(&ui, "Head"), Property::Rotation), [0]);
}

#[test]
fn the_row_of_what_is_picked_comes_into_view() {
    let mut ui = begin("Adventure");
    ui.press("toolbar/work/animate").unwrap();
    // Every coin turns, and so has a row above it.
    for (name, row) in [("Enemy", 4.0), ("Coin", 0.0)] {
        ui.press("middle/scene/objects/all/Camera/pick").unwrap();
        select(&mut ui, name);
        ui.drag_on("timeline", &[[40.0, 39.0 + 26.0 * row]])
            .unwrap();
        ui.run(&format!("expect middle/inspector/object/name {name}"))
            .unwrap();
    }
}

#[test]
fn a_motion_is_one_press_and_so_is_none() {
    let mut ui = begin("Animation");
    select(&mut ui, "Figure");
    let still = ui.screen().document().clone();
    ui.press("middle/inspector/object/motions/rows/0/motion/Spin")
        .unwrap();
    let turn = find(&ui, "Figure").rotation;
    assert!((turn.at(120.0).y - turn.at(0.0).y).abs() >= 360.0);
    ui.press("middle/inspector/object/motions/still").unwrap();
    assert!(find(&ui, "Figure").rotation.keys().is_empty());
    ui.key("mod+z").unwrap();
    ui.key("mod+z").unwrap();
    assert_eq!(ui.screen().document(), &still, "a step each");
}

#[test]
fn a_figure_is_painted_and_sized_as_one() {
    let mut ui = begin("Animation");
    ui.press("toolbar/work/build").unwrap();
    select(&mut ui, "Figure");
    let hips = find(&ui, "Figure").color;
    let swatches = "middle/inspector/object/color/swatches";
    ui.drag_on(swatches, &[[119.0, 51.0]]).unwrap();
    assert_eq!(find(&ui, "Figure").color, hips, "not its trousers");
    assert_eq!(find(&ui, "Chest").color, find(&ui, "Left upper arm").color);
    assert!(find(&ui, "Chest").color.g > 0.6);

    ui.press("middle/center/tools/tool/Size").unwrap();
    ui.run("gone middle/inspector/property/Size").unwrap();
    let tall = |ui: &Ui| {
        let [low, high] = sides(ui, "Figure", 0.0);
        (high - low, low.y)
    };
    let before = tall(&ui);
    let id = find(&ui, "Figure").id();
    let placed = ui.screen().document().placed(id, 0.0).unwrap();
    let gizmo = Gizmo::new(Tool::Scale, &placed, view(&mut ui));
    let tip = *gizmo.lines()[1].last().unwrap();
    ui.drag_on(VIEW, &[tip, [tip[0], tip[1] - 30.0]]).unwrap();
    let grown = tall(&ui).0 / before.0;
    assert!(grown.min_element() > 1.1, "{grown}");
    assert!((grown.max_element() - grown.min_element()).abs() < 0.01);
}

#[test]
fn play_is_as_the_player_whatever_is_selected() {
    let mut ui = begin("Blank");
    ui.press("toolbar/right/play").unwrap();
    ui.run("expect toolbar/message/status Add something to play as")
        .unwrap();
    let mut ui = begin("Adventure");
    select(&mut ui, "Platform");
    ui.press("toolbar/right/play").unwrap();
    assert!(ui.screen().is_in_play_mode());
    let texts = rndr_paint::frame(ui.app()).texts();
    assert!(texts.iter().any(|text| text.text == "Lives"));
    let hips = |ui: &mut Ui| {
        let at = find(ui, "Player").id();
        let mut all = ui.screen().document().objects().iter();
        let at = all.position(|o| o.id() == at).unwrap();
        ui.screen().shown().lock().unwrap().cubes[at].position
    };
    let from = hips(&mut ui);
    ui.hold("w").unwrap();
    ui.wait(400);
    assert!(hips(&mut ui).z < from.z - 0.2, "the level is ahead");
}

struct Folder(std::path::PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_scene_is_saved_where_it_is_said_and_opened_again() {
    let name = format!("rndr-studio-{}", std::process::id());
    let folder = Folder(std::env::temp_dir().join(name));
    std::fs::create_dir_all(&folder.0).unwrap();
    let path = folder.0.join("mine.motion.json");
    let mut ui = begin("Blank");
    ui.run("expect toolbar/message/status Untitled").unwrap();
    let choose = |ui: &mut Ui, kind: FileDialogKind, path: Option<std::path::PathBuf>| {
        ui.frame();
        let dialog = take_file_dialog(ui.app().world_mut()).unwrap();
        assert_eq!(dialog.kind, kind);
        send(ui.app().world_mut(), FileChosen { path });
        ui.frame();
        ui.frame();
    };
    let add = format!("{LIBRARY}/rows/0/thing/Wall/tile/add");
    ui.press(&add).unwrap();
    ui.key("mod+s").unwrap();
    choose(&mut ui, FileDialogKind::Save, None);
    assert!(ui.screen().is_changed(), "calling it off saves nothing");
    ui.press("toolbar/save").unwrap();
    choose(&mut ui, FileDialogKind::Save, Some(path.clone()));
    assert!(path.exists() && !ui.screen().is_changed());
    ui.run("expect toolbar/message/status mine").unwrap();
    // From now on it is that file.
    ui.press(&add).unwrap();
    ui.key("mod+s").unwrap();
    ui.frame();
    assert_eq!(take_file_dialog(ui.app().world_mut()), None);
    let saved = ui.screen().document().clone();

    // What isn't saved is asked about.
    ui.press(&add).unwrap();
    ui.press("toolbar/file/new").unwrap();
    ui.run("expect leaving/ask Save the changes").unwrap();
    ui.press("leaving/cancel").unwrap();
    ui.run("gone leaving\ngone cards").unwrap();
    ui.press("toolbar/file/new").unwrap();
    ui.press("leaving/discard").unwrap();
    ui.press("cards/row/0/card/Co-op brawl/begin").unwrap();
    let heroes = ui.screen().document().objects().iter();
    assert_eq!(heroes.filter(|o| o.role == Role::Hero).count(), 2);
    ui.press("toolbar/file/open").unwrap();
    choose(&mut ui, FileDialogKind::Open, Some(path.clone()));
    assert_eq!(ui.screen().document(), &saved);

    // Or dropped on the window.
    ui.press("toolbar/file/new").unwrap();
    let position = ui.app().world().resource::<Input>().unwrap();
    let position = position.pointer.position;
    send(
        ui.app().world_mut(),
        FileDrop {
            path,
            position: Some(position),
        },
    );
    ui.frame();
    ui.run("gone cards").unwrap();
    assert_eq!(ui.screen().document(), &saved);
}

#[test]
fn a_model_dropped_on_the_choice_of_scenes_starts_a_new_one() {
    let name = format!("rndr-studio-drop-{}", std::process::id());
    let folder = Folder(std::env::temp_dir().join(name));
    std::fs::create_dir_all(&folder.0).unwrap();
    let scene = folder.0.join("mine.motion.json");
    let model = folder.0.join("Person.glb");
    std::fs::write(&model, person::glb()).unwrap();
    std::fs::write(folder.0.join("Bad.glb"), "nothing").unwrap();
    let mut ui = open(Editor::open(&scene).unwrap());
    ui.key("mod+s").unwrap();
    ui.frame();
    let saved = std::fs::read(&scene).unwrap();
    ui.press("toolbar/file/new").unwrap();
    for (file, starts) in [("Bad.glb", false), ("Person.glb", true)] {
        let position = Some([600.0, 400.0]);
        let path = folder.0.join(file);
        send(ui.app().world_mut(), FileDrop { path, position });
        ui.frame();
        assert_eq!(ui.run("gone cards").is_ok(), starts, "{file}");
    }
    // Only the model is in it, and the old file isn't its own.
    let first = &ui.screen().document().objects()[0];
    assert_eq!(first.name, "Person");
    ui.key("mod+s").unwrap();
    ui.frame();
    assert!(take_file_dialog(ui.app().world_mut()).is_some());
    assert_eq!(std::fs::read(&scene).unwrap(), saved);
}

#[test]
fn something_spins_in_a_long_video_too() {
    let mut project = Project::default();
    project.edit(Edit::SetLastFrame(30_000)).unwrap();
    project.add(Object::cube("Top", Color::WHITE)).unwrap();
    let name = format!("rndr-studio-spin-{}", std::process::id());
    let folder = Folder(std::env::temp_dir().join(name));
    std::fs::create_dir_all(&folder.0).unwrap();
    let path = folder.0.join("long.motion.json");
    std::fs::write(&path, project.document().to_json()).unwrap();
    let mut ui = open(Editor::open(&path).unwrap());
    ui.press("toolbar/work/animate").unwrap();
    select(&mut ui, "Top");
    ui.press("middle/inspector/object/motions/rows/0/motion/Spin")
        .unwrap();
    assert_eq!(find(&ui, "Top").rotation.keys().len(), 2);
}

#[test]
fn an_enemy_doesnt_start_right_beside_the_player() {
    let mut ui = Harness::build(Editor::welcome(), (1240.0, 780.0), |_| {});
    rndr_motion_ui::install(ui.app());
    let people = "middle/scene/library/all/rows/0/thing";
    ui.run(&format!(
        "press cards/row/1/card/Blank/begin
         press middle/scene/library/all/sections/section/People
         press {people}/Player/tile/add
         press {people}/Enemy/tile/add"
    ))
    .unwrap();
    let document = ui.screen().document();
    let place = |role: Role| {
        let mut all = document.objects().iter();
        all.find(|o| o.role == role).unwrap().position.at(0.0)
    };
    let (player, enemy) = (place(Role::Hero), place(Role::Enemy));
    assert!((enemy - player).length() > 2.4, "{enemy} {player}");
    assert!((enemy.y - player.y).abs() < 0.01, "on the floor too");
}
