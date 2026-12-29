//! Two friends and someone who waits for them, who talk before they fight.
//!
//! `cargo run --release -p rndr_game --example talk`
//!
//! Name up to three `.glb` files after `--` for people with faces: the two heroes and the
//! other one. `cargo run -p rndr_character --example lineup -- people` makes some.

use rndr_game::prelude::*;

const BRICK: Color = Color::rgb(0.46, 0.4, 0.42); // design-lint: A thing in the scene has it.
const GROUND: Color = Color::rgb(0.3, 0.31, 0.35); // design-lint: A thing in the scene has it.
const WARM: Color = Color::rgb(1.0, 0.82, 0.62); // design-lint: A thing in the scene has it.
const COLD: Color = Color::rgb(0.6, 0.78, 1.0); // design-lint: A thing in the scene has it.

fn main() {
    let files: Vec<String> = std::env::args().skip(1).collect();
    talk(&files).run();
}

fn talk(files: &[String]) -> Player {
    let person = |at: usize| files.get(at);
    let fits = |made: Result<ObjectId, String>| made.unwrap_or_else(|error| panic!("{error}"));
    let mut level = match person(0) {
        Some(file) => Level::with_hero(file).unwrap_or_else(|error| panic!("{error}")),
        None => Level::new(),
    };
    let teo = level.hero();
    level.name(teo, "Teo");
    let by = [1.5, 0.0, 0.4];
    let nix = match person(1) {
        Some(file) => fits(level.add_hero_from(file, by)),
        None => level.add_hero(by),
    };
    level.name(nix, "Nix");
    let there = [0.6, 0.0, 14.0];
    let boss = match person(2) {
        Some(file) => fits(level.enemy_from(file, there)),
        None => level.enemy(there),
    };
    level.name(boss, "Mr. Grey");
    level.turn(boss, 180.0);
    alley(&mut level);

    level
        .play("Talk")
        .on_start(move |game| {
            game.talk([
                Line::new(teo, "You came. I wasn't sure that you would.").feeling(Feeling::Happy),
                Line::new(nix, "Somebody has to keep you out of trouble.").feeling(Feeling::Happy),
                Line::new(teo, "He is up ahead. Stay close to me."),
            ]);
        })
        .each_step(move |game| {
            let near = game.feet_of(boss).is_some_and(|at| {
                let mut heroes = game.heroes().into_iter();
                heroes.any(|who| {
                    game.feet_of(who)
                        .is_some_and(|feet| feet.distance(at) < 6.0)
                })
            });
            if near && game.number("met") == 0.0 {
                game.set_number("met", 1.0);
                game.talk([
                    Line::new(boss, "How sweet. Two for the price of one."),
                    Line::new(nix, "Is that all you've got? One old man?")
                        .to(boss)
                        .feeling(Feeling::Surprised),
                    Line::new(boss, "Old enough to know how this ends.").feeling(Feeling::Angry),
                ]);
            }
        })
        .when(PlayEvent::Struck, move |game, hit| {
            if hit.who == Some(boss) {
                game.chat([Line::new(teo, "Got him! Keep going!").feeling(Feeling::Happy)]);
            }
        })
}

/// Walls on both sides, and a lamp where they talk.
fn alley(level: &mut Level) {
    level.dark(0.12);
    let mut block = |name: &str, color, at: [f32; 3], size: [f32; 3]| {
        let mut block = Object::cube(name, color);
        block.scale = Track::new(size.into());
        level.add(block, at);
    };
    block("Ground", GROUND, [0.75, -0.08, 7.0], [9.0, 0.2, 26.0]);
    for x in [-3.8, 5.3] {
        block("Wall", BRICK, [x, 3.0, 7.0], [0.3, 6.0, 26.0]);
    }
    for z in [-6.0, 20.0] {
        block("End", BRICK, [0.75, 3.0, z], [9.4, 6.0, 0.3]);
    }
    for (x, z) in [(-3.1, 3.6), (-2.2, 3.9), (4.5, 8.0)] {
        block("Box", GROUND, [x, 0.4, z], [0.8; 3]);
    }
    for (color, at) in [
        (WARM, [-3.4, 2.8, 2.6]),
        (WARM, [4.9, 2.8, -1.8]),
        (COLD, [4.9, 2.8, 5.0]),
        (WARM, [4.9, 2.8, 11.4]),
        (COLD, [-3.4, 2.8, 9.4]),
    ] {
        level.light(LocalLight::point(Vec3::from(at), color, 26.0, 14.0));
        let mut bulb = Object::new(Shape::Sphere, "Bulb", color);
        bulb.scale = Track::new(Vec3::splat(0.2));
        bulb.look = Some(Look {
            glow: 0.9,
            ..Look::default()
        });
        bulb.role = Role::Scenery;
        level.add(bulb, at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn they_talk_then_walk_and_talk_again() {
        let mut game = talk(&[]).rehearse();
        game.wait(0.5);
        assert!(game.game().is_talking());
        assert!(game.words().iter().any(|words| words == "Teo"));
        for _ in 0..3 {
            game.press(0, "jump");
            game.wait(0.5);
        }
        assert!(!game.game().is_talking());
        for player in [0, 1] {
            game.hold(player, "up");
        }
        let mut waits = 0;
        while !game.game().is_talking() && waits < 60 {
            game.wait(0.25);
            waits += 1;
        }
        let said = game.game().spoken().unwrap();
        assert_eq!(said.name, "Mr. Grey");
    }
}
