//! Play mode, with the keys and the pointer a person would use.

use rndr_core::{send, Input, KeyCode, KeyEvent, LogicalKey, Modifiers, WindowFocus};
use rndr_kit::Harness;
use rndr_motion::glam::Vec3;
use rndr_motion::Role;
use rndr_motion_ui::Editor;

type Ui = Harness<Editor>;

fn start() -> Ui {
    let mut ui = Harness::build(Editor::default(), (1240.0, 780.0), |_| {});
    rndr_motion_ui::install(ui.app());
    ui.frame();
    ui.press("transport/mode").unwrap();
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

fn let_go(ui: &mut Ui, letter: char) {
    let mut key = KeyEvent::character(letter, Modifiers::new());
    key.released = true;
    let input = ui.app().world_mut().resource_mut::<Input>().unwrap();
    input.keys.push(key);
    ui.frame();
}

#[test]
fn a_key_moves_it_for_as_long_as_it_is_down() {
    let mut ui = start();
    let document = ui.screen().document().clone();
    let from = hero(&mut ui);
    ui.key("w").unwrap();
    ui.wait(1000);
    let went = hero(&mut ui).distance(from);
    assert!((0.6..1.0).contains(&went), "{went}");
    let_go(&mut ui, 'w');
    ui.wait(500);
    let stopped = hero(&mut ui);
    ui.wait(500);
    assert_eq!(hero(&mut ui), stopped);

    // With Shift it is faster.
    ui.app().world_mut().resource_mut::<Input>().unwrap().shift = true;
    ui.key("left").unwrap();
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
    for key in ["delete", "k", "ctrl+z", "tab", "space"] {
        ui.key(key).unwrap();
    }
    assert!(ui.screen().is_in_play_mode() && !ui.screen().is_playing());
    assert_eq!(ui.screen().document().objects().len(), 1);
    ui.press("bar/stop").unwrap();
    ui.run("expect transport/mode\ngone bar/stop").unwrap();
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
    ui.key("w").unwrap();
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
    ui.drag(
        "viewport",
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
    ui.press("transport/mode").unwrap();
    assert!(!ui.screen().is_in_play_mode());
    ui.run("expect toolbar/message/status Add something to play as")
        .unwrap();
}

#[test]
fn an_object_is_given_a_role_in_the_inspector() {
    let mut ui = start();
    ui.key("escape").unwrap();
    ui.press("middle/inspector/role/rows/1/role/Coin").unwrap();
    assert_eq!(ui.screen().document().objects()[0].role, Role::Coin);
    ui.key("ctrl+z").unwrap();
    assert_eq!(ui.screen().document().objects()[0].role, Role::Solid);
}
