//! Two players at one keyboard, with keys, questions and levels of their own.

use std::cell::RefCell;
use std::rc::Rc;

use rndr_core::{children_of, Color, KeyCode, Label};
use rndr_kit::Harness;
use rndr_motion::glam::Vec3;
use rndr_motion::{Document, Object, Play, PlayEvent, Project, Role, Strength};
use rndr_motion_ui::{Player, Stage};

type Ui = Harness<Player>;

fn level(heroes: usize) -> Document {
    let mut project = Project::default();
    for (at, name) in ["Ann", "Bo"].into_iter().take(heroes).enumerate() {
        let place = Vec3::new(1.0 - 2.0 * at as f32, 0.5, 0.0);
        let mut cube = Object::cube(name, Color::WHITE).at(place);
        cube.role = Role::Hero;
        project.add(cube).unwrap();
    }
    project.document().clone()
}

fn start(player: Player) -> Ui {
    let mut ui = Harness::build(player, (1280.0, 800.0), |_| {});
    Player::install(ui.app());
    ui.frame();
    ui
}

fn places(ui: &mut Ui) -> [Vec3; 2] {
    let shown = ui.screen().shown();
    let cubes = &shown.lock().unwrap().cubes;
    [cubes[0].position, cubes[1].position]
}

fn texts(ui: &mut Ui) -> String {
    let texts = rndr_paint::frame(ui.app()).texts();
    let mut all: String = texts.into_iter().map(|t| t.text + "\n").collect();
    let world = ui.app().world();
    let mut next = Vec::from_iter(rndr_kit::entity::<Player>(world, "hud"));
    while let Some(entity) = next.pop() {
        if let Some(label) = world.get::<Label>(entity) {
            all += &format!("{}\n", label.text);
        }
        next.extend(children_of(world, entity).into_iter().rev());
    }
    all
}

/// Writes down what happens.
#[derive(Clone, Default)]
struct Notes(Rc<RefCell<Vec<String>>>);

impl Notes {
    fn add(&self, words: impl Into<String>) {
        self.0.borrow_mut().push(words.into());
    }
    fn take(&self) -> Vec<String> {
        self.0.take()
    }
}

#[test]
fn each_has_half_of_the_keyboard() {
    let mut ui = start(Player::new("Two", &level(2), None));
    let told = texts(&mut ui);
    assert!(told.contains("Player 1: WASD to move  ·  Shift to run  ·  Space to jump"));
    assert!(told.contains("Player 2: Arrows to move  ·  H to run  ·  J to jump"));
    assert!(told.contains("P1\nP2\n"), "{told}");
    let from = places(&mut ui);
    ui.hold("w").unwrap();
    ui.wait(700);
    let then = places(&mut ui);
    assert!(then[0].z > from[0].z + 0.4 && then[1] == from[1]);
    ui.key("j").unwrap();
    ui.wait(200);
    assert!(places(&mut ui)[1].y > from[1].y + 0.4);
    assert!(places(&mut ui)[0].y < 0.6);
}

#[test]
fn keys_of_its_own_ask_the_rules() {
    let notes = Notes::default();
    let (opens, holds) = (notes.clone(), notes.clone());
    let player = Player::new("Keys", &level(2), None)
        .action("open", [KeyCode::Letter('E'), KeyCode::Letter('k')], None)
        .on_press("open", move |game, who| {
            let name = game.name_of(who).unwrap().to_owned();
            opens.add(name);
        })
        .each_step(move |game| {
            let first = game.heroes()[0];
            if game.is_held(first, "open") {
                holds.add("held");
            }
        });
    let mut ui = start(player);
    let told = texts(&mut ui);
    assert!(told.contains("E to open") && told.contains("K to open"));
    assert!(!told.contains("K to punch"), "that key was given away");
    ui.key("e").unwrap();
    ui.key("k").unwrap();
    let all = notes.take();
    assert!(all.contains(&"Ann".to_owned()) && all.contains(&"Bo".to_owned()));
    assert!(all.contains(&"held".to_owned()));
}

#[test]
fn a_question_waits_for_an_answer() {
    let notes = Notes::default();
    let chosen = notes.clone();
    let player = Player::new("Ask", &level(2), None)
        .on_start(|game| game.ask("Who plays?", &["One player", "Two players"]))
        .on_choice(move |game, question, at| {
            chosen.add(format!("{} {}", question.title, question.options[at]));
            if at == 0 {
                let other = game.heroes()[1];
                game.remove(other);
            }
        });
    let mut ui = start(player);
    ui.wait(100);
    assert!(texts(&mut ui).contains("Two players"));
    let from = places(&mut ui);
    ui.hold("w").unwrap();
    ui.wait(500);
    assert_eq!(places(&mut ui), from, "it waits");
    // That went up, around to the last.
    ui.key("down").unwrap();
    ui.key("down").unwrap();
    ui.key("enter").unwrap();
    ui.wait(100);
    assert_eq!(notes.take(), ["Who plays? Two players"]);
    assert!(!texts(&mut ui).contains("Who plays?"));
    ui.wait(500);
    assert!(places(&mut ui)[0].z > from[0].z + 0.2);
}

#[test]
fn an_answer_can_be_clicked_or_be_a_number() {
    for by_click in [true, false] {
        let notes = Notes::default();
        let chosen = notes.clone();
        let player = Player::new("Ask", &level(1), None)
            .on_start(|game| game.ask("Ready?", &["Yes", "No"]))
            .on_choice(move |_, _, at| chosen.add(at.to_string()));
        let mut ui = start(player);
        ui.wait(100);
        if by_click {
            ui.press("hud/asks/card/option/1").unwrap();
        } else {
            ui.key("2").unwrap();
        }
        ui.wait(100);
        assert_eq!(notes.take(), ["1"]);
    }
}

#[test]
fn levels_come_one_after_the_other() {
    let notes = Notes::default();
    let starts = notes.clone();
    let player = Player::new("Levels", &level(1), None)
        .then(Stage::new(level(2), None))
        .on_start(move |game| starts.add(format!("{} {}", game.level(), game.heroes().len())))
        .action("win", [KeyCode::Letter('v')], None)
        .on_press("win", |game, _| game.win())
        .action("leave", [KeyCode::Letter('b')], None)
        .on_press("leave", |game, _| game.go_to(0));
    let mut ui = start(player);
    ui.key("v").unwrap();
    ui.wait(100);
    assert!(texts(&mut ui).contains("Next level"));
    ui.press("hud/middle/card/again").unwrap();
    ui.wait(100);
    ui.key("v").unwrap();
    ui.wait(100);
    assert!(texts(&mut ui).contains("Play again"), "it was the last");
    ui.key("enter").unwrap();
    ui.wait(100);
    ui.key("v").unwrap();
    ui.key("enter").unwrap();
    ui.wait(100);
    ui.key("b").unwrap();
    ui.wait(100);
    assert_eq!(notes.take(), ["0 1", "1 2", "0 1", "1 2", "0 1"]);
}

#[test]
fn health_counts_and_banners_show() {
    let player = Player::new("Health", &level(2), None)
        .on_start(|game| {
            let strength = Strength {
                health: 4.0,
                ..Strength::default()
            };
            for hero in game.heroes() {
                game.set_strength(hero, strength);
            }
            game.show("Round", 2);
            game.banner("Fight!");
        })
        .action("ouch", [KeyCode::Letter('o')], None)
        .on_press("ouch", |game: &mut Play, who| {
            game.hurt(who, 1.0, Vec3::X);
        })
        .when(PlayEvent::Hit, |game, what| {
            let left = game.health(what.who.unwrap());
            game.show("Left", left);
        });
    let mut ui = start(player);
    ui.wait(100);
    let told = texts(&mut ui);
    for words in ["Ann", "Bo", "Round\n2", "Fight!"] {
        assert!(told.contains(words), "{words}: {told}");
    }
    ui.key("o").unwrap();
    ui.wait(2500);
    let told = texts(&mut ui);
    assert!(
        told.contains("Left\n3") && !told.contains("Fight!"),
        "{told}"
    );
}
