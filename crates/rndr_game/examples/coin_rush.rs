//! Take every coin before the time is up. Each one gives some more of it.
//!
//! `cargo run --release -p rndr_game --example coin_rush`

use rndr_game::prelude::*;

const SECONDS: f32 = 30.0;
const MORE: f32 = 3.0;

fn main() {
    let mut level = Level::new();
    level.sky(SkyKind::Sunset);
    level.put(Piece::CoinRow, [0.0, 0.0, 5.0]);
    level.put(Piece::Hammer, [0.0, 0.0, 9.0]);
    level.put_turned(Piece::Stairs, [0.0, 0.0, 14.0], 180.0);
    level.put(Piece::Platform, [0.0, 0.0, 17.0]);
    level.put(Piece::CoinArc, [0.0, 1.0, 17.0]);
    level.put(Piece::Checkpoint, [3.5, 0.0, 17.0]);
    level.put(Piece::Crates, [-3.5, 0.0, 14.0]);
    level.enemy([2.0, 0.0, 25.0]);
    level.put(Piece::Door, [0.0, 0.0, 30.0]);
    level.put(Piece::Goal, [0.0, 0.0, 34.0]);

    // Something that no piece does: it goes round, by a rule below.
    let mut ghost = Object::new(Shape::Sphere, "Ghost", Color::rgb(0.8, 0.5, 1.0));
    ghost.role = Role::Danger;
    let ghost = level.add(ghost, [0.0, 0.6, 22.0]);

    level
        .play("Coin rush")
        .on_start(|game| game.say("Take every coin before the time is up"))
        .on(PlayEvent::Coin, |game| {
            game.say(format!("{MORE} more seconds"));
        })
        .each_step(move |game| {
            let score = game.score();
            let (x, z) = score.seconds.sin_cos();
            game.move_to(ghost, Vec3::new(x * 2.5, 0.6, 22.0 + z * 2.5));

            let left = SECONDS + MORE * score.coins as f32 - score.seconds;
            let before = left + game.passed().as_secs_f32();
            if left <= 0.0 {
                game.lose();
            } else if left <= 5.0 && left.ceil() < before.ceil() {
                game.say(format!("{} seconds left", left.ceil()));
            }
        })
        .run();
}
