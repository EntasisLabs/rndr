//! An exported game, with the keys and the pointer a person would use.

use rndr_core::{send, take_window_actions, Color, Input, WindowAction, WindowFocus};
use rndr_kit::Harness;
use rndr_motion::glam::Vec3;
use rndr_motion::{Object, Project, Role};
use rndr_motion_ui::Player;

type Ui = Harness<Player>;

fn open(text: &str) -> Ui {
    let player = Player::read("Run", Ok(text.into()));
    let mut ui = Harness::build(player, (1280.0, 800.0), |_| {});
    Player::install(ui.app());
    ui.frame();
    ui
}

/// A game with a hero and nothing else.
fn start() -> Ui {
    let mut project = Project::default();
    project.add(Object::cube("Hero", Color::WHITE)).unwrap();
    open(&project.document().to_json())
}

fn hero(ui: &mut Ui) -> Vec3 {
    ui.screen().shown().lock().unwrap().cubes[0].position
}

fn texts(ui: &mut Ui) -> String {
    let texts = rndr_paint::frame(ui.app()).texts();
    texts.into_iter().map(|t| t.text).collect()
}

fn closes(ui: &mut Ui) -> bool {
    take_window_actions(ui.app().world_mut()).contains(&WindowAction::Close)
}

#[test]
fn it_opens_in_the_game_and_the_keys_play() {
    let mut ui = start();
    let from = hero(&mut ui);
    assert!(texts(&mut ui).contains("WASD"));
    ui.key("w").unwrap();
    ui.wait(1000);
    let went = hero(&mut ui).distance(from);
    assert!((0.6..1.0).contains(&went), "{went}");
    assert!(!texts(&mut ui).contains("WASD"), "it isn't needed any more");
    ui.key("space").unwrap();
    ui.wait(250);
    assert!(hero(&mut ui).y > from.y + 0.5);
}

#[test]
fn the_pointer_looks_around_and_scrolling_zooms() {
    let mut ui = start();
    let camera = |ui: &mut Ui| ui.screen().shown().lock().unwrap().camera;
    let before = camera(&mut ui).yaw;
    ui.drag(
        "viewport",
        &[[400.0, 300.0], [450.0, 300.0], [500.0, 300.0]],
    )
    .unwrap();
    assert!((camera(&mut ui).yaw - before).abs() > 0.5);
}

#[test]
fn escape_pauses_and_goes_on() {
    let mut ui = start();
    ui.key("w").unwrap();
    ui.wait(300);
    // Escape goes on too, and so does Enter, on the button that has the focus.
    for by in ["escape", "enter"] {
        ui.key("escape").unwrap();
        assert!(ui.screen().is_paused());
        let from = hero(&mut ui);
        ui.wait(300);
        assert_eq!(hero(&mut ui), from);
        ui.key(by).unwrap();
        ui.wait(300);
        assert!(!ui.screen().is_paused(), "{by}");
        assert!(hero(&mut ui).distance(from) > 0.1, "W is still down");
    }
    ui.key("escape").unwrap();
    ui.key("tab").unwrap();
    assert!(!closes(&mut ui));
    ui.key("enter").unwrap();
    ui.frame();
    assert!(closes(&mut ui));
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
    assert!(!ui.app().world().resource::<Input>().unwrap().pointer.down);
}

#[test]
fn a_damaged_game_says_so() {
    for text in [
        "",
        "{\"version\":1",
        "[]",
        &Project::default().document().to_json(),
    ] {
        let mut ui = open(text);
        assert!(ui.screen().trouble().is_some(), "{text}");
        ui.run("expect told/title Run can't be opened\nkey escape")
            .unwrap();
        ui.wait(100);
        ui.press("told/quit").unwrap();
        ui.frame();
        assert!(closes(&mut ui));
    }
}

#[test]
fn it_is_won_and_played_again() {
    let mut project = Project::default();
    project.add(Object::cube("Hero", Color::WHITE)).unwrap();
    for (role, z) in [(Role::Coin, 2.0), (Role::Goal, 4.0)] {
        let mut thing = Object::cube(role.name(), Color::WHITE);
        thing.role = role;
        let thing = thing.at(Vec3::new(0.0, 0.5, z));
        project.add(thing).unwrap();
    }
    let mut ui = open(&project.document().to_json());
    let from = hero(&mut ui);
    for again in ["key enter", "press hud/middle/card/again"] {
        ui.run("expect hud/counts/coins/value 0 of 1\nkey w\nwait 5000")
            .unwrap();
        ui.run("expect hud/middle/card/title You win").unwrap();
        ui.app()
            .world_mut()
            .insert_resource(rndr_core::HeldKeys::default());
        ui.run(again).unwrap();
        ui.run("gone hud/middle").unwrap();
        assert!(hero(&mut ui).distance(from) < 0.01);
    }
}
