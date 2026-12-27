//! Two friends against waves of thugs and their boss, at one keyboard or with gamepads.
//!
//! `cargo run --release -p rndr_game --example co_op_brawl`
//!
//! Everything here is made of simple shapes. With files, `Level::with_hero`,
//! `add_hero_from`, `enemy_from`, `learn` and `prop` take their place, and the rules stay
//! as they are.

use rndr_game::prelude::*;

/// How many thugs come in each wave. The boss is the last.
const WAVES: [usize; 3] = [2, 4, 5];
/// How far a hit reaches is in heights of who hits, and times are in seconds.
const KICK: Attack = Attack {
    damage: 2.0,
    push: 1.6,
    ..Attack::kick()
};
const SPIN: Attack = Attack {
    damage: 1.5,
    ..Attack::spin()
};
const SLAM: Attack = Attack {
    damage: 3.0,
    starts: 0.9,
    push: 2.0,
    ..Attack::punch()
};

fn main() {
    game().run();
}

/// The whole game, for `run` and for the test below.
fn game() -> Player {
    let street = arena(SkyKind::Sunset);
    let mut roof = arena(SkyKind::Night);
    roof.put(Piece::Crates, [-4.0, 0.0, 5.0]);
    roof.put(Piece::Platform, [0.0, 0.0, 8.5]);

    street
        .play("Co-op brawl")
        .then(roof)
        .action(
            "kick",
            [KeyCode::Letter('e'), KeyCode::Letter('i')],
            PadButton::East,
        )
        .action(
            "spin",
            [KeyCode::Letter('r'), KeyCode::Letter('o')],
            PadButton::North,
        )
        .action(
            "help",
            [KeyCode::Letter('g'), KeyCode::Letter('u')],
            PadButton::RightTrigger,
        )
        .on_start(start)
        .on_choice(|game, question, answer| {
            if question.title == "Who plays?" && answer == 0 {
                let friend = game.heroes()[1];
                game.remove(friend);
            }
        })
        .on_press("kick", |game, who| {
            game.attack(who, KICK);
        })
        .on_press("spin", |game, who| {
            game.attack(who, SPIN);
        })
        .on_press("help", help)
        .when(PlayEvent::Beaten, |game, what| {
            // Some leave something to eat.
            if game.score().beaten % 3 == 0 {
                drop_food(game, what.at);
            }
        })
        .each_step(eat)
        .each_step(next_wave)
}

fn arena(sky: SkyKind) -> Level {
    let mut level = Level::new();
    level.sky(sky);
    let ann = level.hero();
    level.name(ann, "Ann");
    level.start_at([1.0, 0.0, -2.0]);
    let bo = level.add_hero([-1.0, 0.0, -2.0]);
    level.name(bo, "Bo");

    // One of each to make more of.
    let thug = level.enemy([0.0, 0.0, 9.0]);
    level.name(thug, "Thug");
    level.hold(thug);
    let boss = level.enemy([0.0, 0.0, 9.0]);
    level.name(boss, "Boss");
    level.resize(boss, 3.0);
    level.hold(boss);

    // Nobody leaves.
    for (place, size) in [
        ([10.5, 0.0, 2.0], [1.0, 6.0, 22.0]),
        ([-10.5, 0.0, 2.0], [1.0, 6.0, 22.0]),
        ([0.0, 0.0, 12.5], [22.0, 6.0, 1.0]),
        ([0.0, 0.0, -8.5], [22.0, 6.0, 1.0]),
    ] {
        level.invisible(place, size);
    }
    let mut ring = Object::cube("Ring", Color::rgb(0.45, 0.42, 0.5));
    ring.scale = Track::new(Vec3::new(20.0, 0.1, 20.0));
    level.add(ring, [0.0, -0.04, 2.0]);
    level
}

fn start(game: &mut Play) {
    // From the front and above, so that both see all of it.
    game.view_from(Some(Vec3::new(0.0, 5.0, -10.0)));
    game.keep_going();
    game.set_lives(Some(4));
    for hero in game.heroes() {
        let strength = Strength {
            health: 10.0,
            ..Strength::default()
        };
        game.set_strength(hero, strength);
    }
    game.set_number("next at", 1.0);
    if game.level() == 0 {
        game.ask("Who plays?", &["One player", "Two players"]);
    }
}

/// Once all are beaten, more come after a while.
fn next_wave(game: &mut Play) {
    let now = game.score().seconds;
    if !game.enemies().is_empty() {
        game.set_number("next at", now + 2.0);
        return;
    }
    let wave = game.number("wave") as usize;
    if now < game.number("next at") || game.score().phase != Phase::Playing {
        return;
    }
    game.set_number("wave", wave as f32 + 1.0);
    match WAVES.get(wave) {
        Some(&count) => {
            game.banner(format!("Wave {}", wave + 1));
            game.show("Wave", wave + 1);
            for n in 0..count {
                let side = if n % 2 == 0 { 8.0 } else { -8.0 };
                come(game, "Thug", Vec3::new(side, 0.0, 2.0 * n as f32), 3.0);
            }
        }
        None if wave == WAVES.len() => {
            game.banner("The boss");
            if let Some(boss) = come(game, "Boss", Vec3::new(0.0, 0.0, 10.0), 20.0) {
                game.set_punch(boss, SLAM);
                game.show_health(boss, "The boss");
            }
        }
        None => game.win(),
    }
}

fn come(game: &mut Play, name: &str, place: Vec3, health: f32) -> Option<ObjectId> {
    let new = game.spawn(game.original(name)?, place)?;
    let strength = Strength {
        health,
        speed: 0.9,
        ..Strength::default()
    };
    game.set_strength(new, strength);
    // It doesn't wait until it sees someone.
    game.rouse(new);
    Some(new)
}

/// Get a friend up who lies near.
fn help(game: &mut Play, who: ObjectId) {
    let Some(at) = game.feet_of(who) else {
        return;
    };
    for friend in game.heroes() {
        let near = game.feet_of(friend).is_some_and(|f| f.distance(at) < 2.5);
        if near && game.revive(friend) {
            game.say("Up you get!");
        }
    }
}

fn drop_food(game: &mut Play, place: Vec3) {
    let mut food = Object::new(Shape::Sphere, "Food", Color::rgb(0.4, 0.9, 0.4));
    food.role = Role::Scenery;
    food.scale = Track::new(Vec3::splat(0.5));
    game.add(food, place + Vec3::Y * 0.4);
}

/// Whoever is hurt and gets to some food eats it.
fn eat(game: &mut Play) {
    while let Some(food) = game.find("Food") {
        let place = game.place_of(food).unwrap_or_default();
        let hungry = game.heroes().into_iter().find(|hero| {
            let near = game.feet_of(*hero).is_some_and(|f| f.distance(place) < 1.0);
            near && !game.is_down(*hero) && game.health(*hero) < 10.0
        });
        let Some(hero) = hungry else {
            return;
        };
        game.heal(hero, 4.0);
        game.remove(food);
    }
}

/// Play it without a window: `cargo test -p rndr_game --example co_op_brawl`.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_can_play_it_to_the_end() {
        let mut game = game().rehearse();
        game.wait(0.2);
        assert!(game.words().contains(&"Who plays?".to_owned()));
        game.choose(1);
        assert_eq!(game.game().heroes().len(), 2);
        for level in 0..2 {
            let mut waves = 0;
            for _ in 0..200 {
                game.wait(0.5);
                assert_eq!(game.game().level(), level);
                if game.game().score().phase == Phase::Won {
                    break;
                }
                // Whoever is near gets a kick, and then all of them go down.
                game.press(0, "kick");
                game.press(1, "spin");
                waves += usize::from(!game.game().enemies().is_empty());
                game.change(|game| {
                    for enemy in game.enemies() {
                        game.hurt(enemy, 5.0, Vec3::Z);
                    }
                });
            }
            assert_eq!(game.game().score().phase, Phase::Won);
            assert_eq!(game.game().score().beaten, 12);
            assert!(waves > 4);
            game.again();
        }
        assert_eq!(game.game().level(), 0, "it starts from the first again");
    }

    #[test]
    fn a_friend_helps_up_and_food_heals() {
        let mut game = game().rehearse();
        game.wait(0.1);
        game.choose(1);
        let [ann, bo] = game.game().heroes()[..] else {
            panic!("two play")
        };
        game.change(|game| game.hurt(ann, 99.0, Vec3::NEG_X));
        assert!(game.game().is_down(ann));
        game.wait(1.0);
        game.press(1, "help");
        assert!(!game.game().is_down(ann));

        game.change(|game| {
            game.hurt(bo, 6.0, Vec3::X);
            let place = game.feet_of(bo).unwrap();
            drop_food(game, place);
        });
        game.wait(0.2);
        assert_eq!(game.game().health(bo), 8.0);
        assert_eq!(game.game().find("Food"), None);
    }
}
