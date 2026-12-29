//! A dark corridor with a few lamps, one of which swings and one of which is about to go out.
//!
//! `cargo run --release -p rndr_game --example corridor`
//!
//! Name a `.glb` file after `--` to be someone else.

use rndr_game::prelude::*;

const WALL: Color = Color::rgb(0.42, 0.45, 0.47); // design-lint: A thing in the scene has it.
const STEEL: Color = Color::rgb(0.24, 0.26, 0.29); // design-lint: A thing in the scene has it.
const RUST: Color = Color::rgb(0.52, 0.27, 0.14); // design-lint: A thing in the scene has it.
const WARM: Color = Color::rgb(1.0, 0.72, 0.42); // design-lint: A thing in the scene has it.
const COLD: Color = Color::rgb(0.62, 0.82, 1.0); // design-lint: A thing in the scene has it.
const ALARM: Color = Color::rgb(1.0, 0.12, 0.08); // design-lint: A thing in the scene has it.

/// How far the corridor goes.
const LONG: f32 = 30.0;
const HIGH: f32 = 3.4;
const WIDE: f32 = 4.4;

fn main() {
    corridor(std::env::args().nth(1)).run();
}

/// `hero` is a file with someone to be.
fn corridor(hero: Option<String>) -> Player {
    let mut level = match hero {
        Some(file) => Level::with_hero(file).unwrap_or_else(|error| panic!("{error}")),
        None => Level::new(),
    };
    level.dark(0.015);

    let mut block = |name: &str, color, at: [f32; 3], size: [f32; 3]| {
        let mut block = Object::cube(name, color);
        block.scale = Track::new(size.into());
        block.look = Some(Look {
            roughness: Some(0.55),
            ..Look::default()
        });
        // `at` is the middle of its underside.
        level.add(block, Vec3::from(at) + Vec3::Y * size[1] / 2.0);
    };
    let half = WIDE / 2.0;
    let middle = LONG / 2.0 - 4.0;
    block("Floor", STEEL, [0.0, -0.18, middle], [WIDE, 0.2, LONG]);
    block("Ceiling", STEEL, [0.0, HIGH, middle], [WIDE, 0.2, LONG]);
    for side in [-1.0, 1.0] {
        let x = side * (half + 0.1);
        block("Wall", WALL, [x, 0.0, middle], [0.2, HIGH, LONG]);
        for at in 0..7 {
            let z = at as f32 * 4.0 - 2.0;
            let x = side * (half - 0.15);
            block("Pillar", STEEL, [x, 0.0, z], [0.3, HIGH, 0.4]);
        }
        let x = side * (half - 0.35);
        block("Pipe", RUST, [x, HIGH - 0.4, middle], [0.16, 0.16, LONG]);
    }
    for end in [-4.1, LONG - 3.9] {
        block("End", WALL, [0.0, 0.0, end], [WIDE, HIGH, 0.2]);
    }
    // Something in the way of the light.
    for (x, z, size) in [(1.3, 3.2, 0.9), (1.45, 4.2, 0.7), (-1.4, 11.0, 1.0)] {
        block("Box", RUST, [x, 0.0, z], [size; 3]);
    }
    for at in 0..9 {
        let x = at as f32 * 0.24 - 0.96;
        block("Bar", STEEL, [x, 0.0, 16.0], [0.07, HIGH, 0.07]);
    }
    let lamp = |level: &mut Level, name: &str, color, at: Vec3| {
        let mut bulb = Object::new(Shape::Sphere, name, color);
        bulb.scale = Track::new(Vec3::splat(0.22));
        bulb.look = Some(Look {
            glow: 0.9,
            ..Look::default()
        });
        bulb.role = Role::Scenery;
        level.add(bulb, at);
        level.light(LocalLight::point(at, color, 7.0, 11.0));
    };
    lamp(&mut level, "Swinging", WARM, Vec3::new(0.0, 2.5, 2.0));
    lamp(&mut level, "Failing", COLD, Vec3::new(0.0, 3.0, 10.0));
    lamp(&mut level, "Alarm", ALARM, Vec3::new(0.0, 2.6, 19.0));
    level.enemy([0.0, 0.0, 13.5]);
    level.put(Piece::Goal, [0.0, 0.0, 23.5]);

    level
        .play("Corridor")
        .each_step(|game| {
            if let Some(bulb) = game.find("Swinging") {
                game.move_to(bulb, swinging(game.score().seconds));
            }
        })
        .on_scene(|game, scene| {
            let now = game.score().seconds;
            scene.lights[0].position = swinging(now);
            let fails = (now * 9.0).sin() * (now * 2.3).sin() > 0.55;
            scene.lights[1].intensity *= if fails { 0.15 } else { 1.0 };
            scene.lights[2].intensity *= 0.55 + 0.45 * (now * 3.0).sin();
        })
}

/// Where the lamp that swings is after so many seconds.
fn swinging(now: f32) -> Vec3 {
    let turned = (now * 1.7).sin() * 0.55;
    Vec3::new(turned.sin() * 1.2, HIGH - turned.cos() * 1.2, 2.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_can_be_walked_through() {
        let mut game = corridor(None).rehearse();
        let before = game.game().feet().z;
        game.hold(0, "up");
        game.wait(1.5);
        assert!(game.game().feet().z > before + 1.0);
    }
}
