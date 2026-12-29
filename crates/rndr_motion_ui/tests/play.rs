//! Play mode, with the keys and the pointer a person would use.

use rndr_core::{send, Color, Input, KeyCode, KeyEvent, LogicalKey, Modifiers, Rect, WindowFocus};
use rndr_kit::Harness;
use rndr_motion::glam::Vec3;
use rndr_motion::{Object, Project, Role, Track};
use rndr_motion_ui::Editor;

type Ui = Harness<Editor>;

fn start() -> Ui {
    let mut ui = Harness::build(Editor::default(), (1240.0, 780.0), |_| {});
    rndr_motion_ui::install(ui.app());
    ui.frame();
    ui.press("toolbar/right/play").unwrap();
    assert!(ui.screen().is_in_play_mode());
    ui
}

/// Where the first object is on screen.
fn hero(ui: &mut Ui) -> Vec3 {
    ui.screen().shown().lock().unwrap().cubes[0].position
}

fn yaw(ui: &mut Ui) -> f32 {
    ui.screen().shown().lock().unwrap().camera.yaw
}

#[test]
fn a_key_moves_it_for_as_long_as_it_is_down() {
    let mut ui = start();
    let document = ui.screen().document().clone();
    let from = hero(&mut ui);
    ui.hold("w").unwrap();
    ui.wait(1000);
    let went = hero(&mut ui).distance(from);
    assert!((0.6..1.0).contains(&went), "{went}");
    ui.release("w").unwrap();
    ui.wait(500);
    let stopped = hero(&mut ui);
    ui.wait(500);
    assert_eq!(hero(&mut ui), stopped);

    // With Shift it is faster.
    ui.app().world_mut().resource_mut::<Input>().unwrap().shift = true;
    ui.hold("left").unwrap();
    ui.wait(1000);
    assert!(hero(&mut ui).distance(stopped) > 1.6);

    ui.key("escape").unwrap();
    assert!(!ui.screen().is_in_play_mode());
    assert_eq!(hero(&mut ui), from, "everything is back where it was");
    assert!(*ui.screen().document() == document && !ui.screen().is_changed());
}

#[test]
fn space_jumps_and_presses_nothing() {
    let mut ui = start();
    let from = hero(&mut ui).y;
    ui.key("space").unwrap();
    ui.wait(250);
    assert!(hero(&mut ui).y > from + 0.5);
    ui.wait(1000);
    assert!((hero(&mut ui).y - from).abs() < 1e-3);
    // These would delete it, or take a step back, in the editor.
    for key in ["delete", "k", "mod+z", "tab", "space"] {
        ui.key(key).unwrap();
    }
    assert!(ui.screen().is_in_play_mode() && !ui.screen().is_playing());
    assert_eq!(ui.screen().document().objects().len(), 1);
    ui.press("bar/stop").unwrap();
    ui.run("expect toolbar/right/play\ngone bar/stop").unwrap();
}

#[test]
fn the_keys_are_where_wasd_is_on_any_keyboard() {
    let mut ui = start();
    let from = hero(&mut ui);
    // On a French one, Z is there.
    let mut key = KeyEvent::character('z', Modifiers::new());
    key.code = Some(KeyCode::Letter('w'));
    assert_eq!(key.logical, LogicalKey::Character('z'));
    let input = ui.app().world_mut().resource_mut::<Input>().unwrap();
    input.keys.push(key);
    ui.wait(500);
    assert!(hero(&mut ui).distance(from) > 0.2);
}

#[test]
fn it_doesnt_run_on_when_another_window_takes_the_keys() {
    let mut ui = start();
    ui.hold("w").unwrap();
    ui.wait(200);
    send(ui.app().world_mut(), WindowFocus::Blurred);
    ui.wait(600);
    let stopped = hero(&mut ui);
    ui.wait(300);
    assert_eq!(hero(&mut ui), stopped);
}

#[test]
fn dragging_looks_around() {
    let mut ui = start();
    let before = yaw(&mut ui);
    ui.drag_on(
        "stage/viewport",
        &[[400.0, 300.0], [450.0, 300.0], [500.0, 300.0]],
    )
    .unwrap();
    assert!((yaw(&mut ui) - before).abs() > 0.5);
    assert!(ui.screen().is_in_play_mode());
}

#[test]
fn it_says_what_is_missing() {
    let mut ui = start();
    ui.key("escape").unwrap();
    ui.key("delete").unwrap();
    ui.press("toolbar/right/play").unwrap();
    assert!(!ui.screen().is_in_play_mode());
    ui.run("expect toolbar/message/status Add something to play as")
        .unwrap();
}

#[test]
fn an_object_is_given_a_role_in_the_inspector() {
    let mut ui = start();
    ui.key("escape").unwrap();
    ui.press("middle/inspector/object/role/rows/1/role/Coin")
        .unwrap();
    assert_eq!(ui.screen().document().objects()[0].role, Role::Coin);
    ui.key("mod+z").unwrap();
    assert_eq!(ui.screen().document().objects()[0].role, Role::Solid);
}

/// A hero, and things in a row ahead of it.
fn level(things: &[Role]) -> Ui {
    let mut project = Project::default();
    project.add(Object::cube("Hero", Color::WHITE)).unwrap();
    for (at, role) in things.iter().enumerate() {
        let at = Vec3::new(0.0, 0.4, 1.2 + at as f32);
        let mut thing = Object::cube(role.name(), Color::WHITE).at(at);
        thing.role = *role;
        thing.scale = Track::new(Vec3::splat(0.2));
        project.add(thing).unwrap();
    }
    let name = format!("rndr-hud-{}-{things:?}.json", std::process::id());
    let path = std::env::temp_dir().join(name);
    std::fs::write(&path, project.document().to_json()).unwrap();
    let editor = Editor::open(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    let mut ui = Harness::build(editor, (1240.0, 780.0), |_| {});
    rndr_motion_ui::install(ui.app());
    ui.frame();
    ui.press("toolbar/right/play").unwrap();
    ui
}

const CARD: &str = "stage/hud/middle/card";

/// All that is written on screen, one below the other, in small letters.
fn texts(ui: &mut Ui) -> String {
    let texts = rndr_paint::frame(ui.app()).texts();
    let mut texts: Vec<String> = texts.into_iter().map(|t| t.text.to_lowercase()).collect();
    // What is over the picture has a shadow, which is a text too.
    texts.dedup();
    texts.join("\n")
}

/// Check that a count shows, and what it is, or that it doesn't.
#[track_caller]
fn counts(ui: &mut Ui, name: &str, value: Option<&str>) {
    let told = texts(ui);
    match value {
        Some(value) => assert!(told.contains(&format!("{name}\n{value}")), "{told}"),
        None => assert!(!told.contains(name), "{told}"),
    }
}

#[track_caller]
fn shows(ui: &mut Ui, words: &str) {
    let told = texts(ui);
    assert!(told.contains(words), "{told}");
}

#[test]
fn a_game_is_won_and_played_again_with_enter() {
    let mut ui = level(&[Role::Coin, Role::Coin, Role::Goal]);
    let from = hero(&mut ui);
    counts(&mut ui, "coins", Some("0 of 2"));
    counts(&mut ui, "time", Some("0:00"));
    counts(&mut ui, "lives", None);
    ui.run(&format!("gone {CARD}")).unwrap();
    ui.key("enter").unwrap();
    ui.hold("w").unwrap();
    ui.wait(1000);
    counts(&mut ui, "coins", Some("1 of 2"));
    ui.wait(4000);
    counts(&mut ui, "coins", Some("2 of 2"));
    shows(&mut ui, "you win");
    ui.release("w").unwrap();
    let won = hero(&mut ui);
    ui.hold("w").unwrap();
    ui.key("space").unwrap();
    ui.wait(500);
    assert!(hero(&mut ui).distance(won) < 0.3, "it only runs out");
    ui.release("w").unwrap();
    ui.key("enter").unwrap();
    ui.run(&format!("gone {CARD}")).unwrap();
    counts(&mut ui, "coins", Some("0 of 2"));
    assert_eq!(hero(&mut ui), from);
    assert!(!ui.screen().is_changed());
}

#[test]
fn a_game_is_lost_and_played_again_with_the_button() {
    let mut ui = level(&[Role::Danger]);
    counts(&mut ui, "lives", Some("3"));
    counts(&mut ui, "coins", None);
    ui.hold("w").unwrap();
    ui.wait(1000);
    counts(&mut ui, "lives", Some("2"));
    ui.wait(20_000);
    counts(&mut ui, "lives", Some("0"));
    shows(&mut ui, "game over");
    ui.release("w").unwrap();
    ui.press(&format!("{CARD}/again")).unwrap();
    ui.run(&format!("gone {CARD}")).unwrap();
    counts(&mut ui, "lives", Some("3"));
}

#[test]
fn a_checkpoint_and_a_door_are_told_for_a_while() {
    let mut ui = level(&[Role::Checkpoint, Role::Coin, Role::Door]);
    ui.hold("w").unwrap();
    ui.wait(900);
    shows(&mut ui, "checkpoint");
    ui.wait(1500);
    shows(&mut ui, "the door is open");
    ui.wait(2500);
    assert!(!texts(&mut ui).contains("the door"));
}

/// It takes no room from the picture, and only its button takes clicks.
#[test]
fn the_picture_is_under_what_is_shown_over_it() {
    let mut ui = level(&[Role::Coin, Role::Goal]);
    let rect = |ui: &mut Ui, path: &str| {
        let world = ui.app().world();
        let entity = rndr_kit::entity::<Editor>(world, path).unwrap();
        *world.get::<Rect>(entity).unwrap()
    };
    let picture = rect(&mut ui, "stage/viewport");
    assert_eq!(rect(&mut ui, "stage/hud"), picture);
    assert!(picture.h > 700.0);
    // From a count, and across the middle where the card will be.
    for (at, by) in [([30.0, 25.0], 80.0), ([600.0, 350.0], -80.0)] {
        let before = yaw(&mut ui);
        let to = [at[0] + by, at[1]];
        ui.drag_on("stage/viewport", &[at, to]).unwrap();
        assert!((yaw(&mut ui) - before).abs() > 0.3);
    }
    ui.hold("w").unwrap();
    ui.wait(9000);
    let button = rect(&mut ui, &format!("{CARD}/again"));
    let middle = button.x + button.w / 2.0;
    assert!((middle - 620.0).abs() < 2.0, "{middle}");
    let mut click = |y: f32| {
        let at = [middle - picture.x, y - picture.y];
        ui.drag_on("stage/viewport", &[at, at, at]).unwrap();
        ui.frame();
        rndr_kit::entity::<Editor>(ui.app().world(), CARD).is_none()
    };
    assert!(!click(button.y - 5.0) && click(button.y + button.h / 2.0));
    let stop = rect(&mut ui, "bar/stop");
    let at = [stop.x + 9.0 - picture.x, stop.y + 9.0 - picture.y];
    ui.drag_on("stage/viewport", &[at, at, at]).unwrap();
    ui.frame();
    assert!(!ui.screen().is_in_play_mode());
}

#[test]
fn the_inspector_says_what_a_role_does() {
    let mut ui = start();
    ui.key("escape").unwrap();
    let does = "middle/inspector/object/role/does";
    ui.run(&format!("expect {does} In the way")).unwrap();
    ui.press("middle/inspector/object/role/rows/2/role/Door")
        .unwrap();
    ui.run(&format!("expect {does} Add a coin first")).unwrap();
}

/// Whether the hero, who has no animations, throws a punch.
fn leans(ui: &mut Ui) -> bool {
    let shown = ui.screen().shown();
    let turn = shown.lock().unwrap().cubes[0].rotation;
    (turn * Vec3::Y).y < 0.99
}

#[test]
fn f_and_a_click_punch_and_a_drag_doesnt() {
    let mut ui = start();
    assert!(!leans(&mut ui));
    ui.key("f").unwrap();
    ui.wait(100);
    assert!(leans(&mut ui));
    ui.wait(1000);
    assert!(!leans(&mut ui));
    let click = |ui: &mut Ui, points: &[[f32; 2]]| {
        ui.drag_on("stage/viewport", points).unwrap();
        ui.wait(100);
        let punched = leans(ui);
        ui.wait(1000);
        punched
    };
    assert!(click(&mut ui, &[[400.0, 300.0]]));
    // A hand isn't quite still.
    assert!(click(&mut ui, &[[400.0, 300.0], [402.0, 301.0]]));
    assert!(!click(&mut ui, &[[400.0, 300.0], [460.0, 300.0]]));
    // And back again is still a drag.
    let back = [[400.0, 300.0], [460.0, 300.0], [400.0, 300.0]];
    assert!(!click(&mut ui, &back));
    ui.key("mod+f").unwrap();
    ui.wait(100);
    assert!(!leans(&mut ui));
}

#[test]
fn an_enemy_is_beaten_and_that_wins() {
    let mut ui = level(&[Role::Enemy]);
    counts(&mut ui, "beaten", Some("0 of 1"));
    counts(&mut ui, "lives", Some("3"));
    counts(&mut ui, "coins", None);
    for _ in 0..12 {
        ui.key("f").unwrap();
        ui.wait(400);
    }
    counts(&mut ui, "beaten", Some("1 of 1"));
    shows(&mut ui, "you win");
    // The click on the button isn't one for the new game.
    ui.press(&format!("{CARD}/again")).unwrap();
    ui.wait(100);
    assert!(!leans(&mut ui));
    ui.run(&format!("gone {CARD}")).unwrap();
    counts(&mut ui, "beaten", Some("0 of 1"));
}
