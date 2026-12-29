# rndr_game

Make a small 3D game in a few lines of Rust, or draw it in the motion editor and give
it rules of its own.

```rust,no_run
use rndr_game::prelude::*;

fn main() {
    let mut level = Level::new();
    level.sky(SkyKind::Day);
    level.put(Piece::CoinRow, [0.0, 0.0, 5.0]);
    level.put(Piece::Hammer, [0.0, 0.0, 9.0]);
    level.put(Piece::Goal, [0.0, 0.0, 14.0]);

    level
        .play("My game")
        .on(PlayEvent::Coin, |game| game.say("Nice!"))
        .run();
}
```

That is a whole game: a hero to walk, run, jump and punch with, a camera behind them,
coins, a hammer to dodge, three lives, a score, sounds, a pause menu, and keyboard and
gamepad. It isn't on crates.io yet, so depend on it from git:

```toml
[dependencies]
rndr_game = { git = "https://github.com/EntasisLabs/rndr" }
```

On Linux, building it needs the headers of ALSA and udev:
`apt install libasound2-dev libudev-dev`.

See longer ones with `cargo run --release -p rndr_game --example coin_rush`, and
`co_op_brawl` for two people at one computer. `corridor` is dark, with lamps and their shadows, and in
`talk` people talk. `five_games` flips through a shooter, an adventure, a story, a race and a farm.

**[The guide](GUIDE.md)** goes from an empty folder to a co-op fighting game, with characters
from files, attacks and keys of your own, waves of enemies, and tests that play it. Read it
first if you have never used this.

## Places

A place is `[x, y, z]`, with Y up and the floor at 0. The hero starts at `[0, 0, 0]` and
looks along +Z, so more Z is further ahead, and +X is to the left. A hero made of shapes
is 2 high, a platform is 1 high, and a jump gets onto it.

## Roles

What something is in the game is its `Role`. Pieces have theirs already, and any object
can have one:

| Role | In the game |
| --- | --- |
| `Solid` | Can be stood on. This is the usual one |
| `Loose` | Falls, rolls and gets pushed |
| `Coin` | Is taken. The last one opens the doors |
| `Danger` | Costs a life |
| `Enemy` | Goes after the hero. Two punches beat it |
| `Checkpoint` | Is where to go on from |
| `Door` | Is shut until all coins are taken |
| `Goal` | Wins. Without one the last coin does |
| `Hero` | Is played by someone, each with their own keys or gamepad |
| `Scenery` | Is only seen |

```rust
use rndr_game::prelude::*;

let mut level = Level::new();
let mut lava = Object::cube("Lava", Color::rgb(1.0, 0.4, 0.1));
lava.role = Role::Danger;
level.add(lava, [2.0, 0.5, 6.0]);
```

## Rules of your own

`on_start`, `on` and `each_step` take a closure, which gets the game as it is being
played. It can look around, and change things:

```rust,no_run
use rndr_game::prelude::*;

let mut level = Level::new();
let gate = level.put(Piece::Wall, [0.0, 0.0, 8.0]);
level.put(Piece::CoinRow, [0.0, 0.0, 4.0]);

level
    .play("Against the clock")
    .on_start(|game| game.say("Take three coins to get through"))
    .on(PlayEvent::Coin, move |game| {
        if game.score().coins == 3 {
            game.remove(gate);
        }
    })
    .each_step(|game| {
        if game.score().seconds > 30.0 {
            game.lose();
        }
    })
    .run();
```

`find("Name")` finds an object, `place_of` says where it is, and `move_to`, `paint` and
`remove` change it. `feet` is where the hero is. `win`, `lose`, `give_life` and
`open_doors` do what they say, and `say` shows some words. A game that starts over has
everything back in its place, but what a closure remembers is its own: reset that in
`on_start`.

## What shows on screen

`hud` says what is where over the picture, and `look` what all of it looks like:

```rust,no_run
use rndr_game::prelude::*;

Level::new()
    .play("My game")
    .look(HudLook::legend())
    .hud(|game, hud| {
        let hero = game.heroes()[0];
        hud.put(HudSpot::TopLeft, HeroCard::of(game, hero).power(0.5));
        hud.put(HudSpot::TopRight, Count::new(Sign::Coin, game.score().coins));
        hud.hits();
    })
    .run();
```

There are bars for bosses, moves that show their keys and how long they wait, combos, clocks, goals,
a radar and arrows to places. [The guide](GUIDE.md#what-shows-on-screen) has all of them.

A HUD can be a file as well: `.hud_file("huds/fight.hud.json")`. The studio has a screen to make one
without code, and [agents can write it](../rndr_motion_ui/HUDS.md) too.

## Characters, animations and sounds

```rust,no_run
use rndr_game::prelude::*;

fn main() -> Result<(), String> {
    let mut level = Level::with_hero("hero.glb")?;
    let hero = level.hero();
    level.learn(hero, "walk.fbx")?;
    level.learn(hero, "punch.fbx")?;
    level.enemy_from("boss.fbx", [0.0, 0.0, 12.0])?;
    level.sound(Moment::Music, "theme.mp3")?;
    level.sound(Moment::On(PlayEvent::Coin), "ding.wav")?;
    level.play("Boss fight").run();
    Ok(())
}
```

Animations are found by their names: idle, walk, run and jump, and one with punch, attack
or hit in it. A file with a single unnamed one goes by the name of the file. `add_hero_from`
adds another player, `prop` a wall or a tree, and `give` puts a sword in a hand. The hero
and the enemies made of shapes need none: they walk, run, jump and punch by themselves.

## The editor

A level can be drawn instead. Save it in the editor, and give it rules by the names that
things have there:

```rust,no_run
use rndr_game::prelude::*;

Player::open("My game", "level.motion.json")
    .on(PlayEvent::Checkpoint, |game| {
        if let Some(bridge) = game.find("Bridge") {
            game.move_to(bridge, Vec3::new(0.0, 0.5, 20.0));
        }
    })
    .run();
```

It goes the other way too: `level.save("level.motion.json")` writes what was built in
code, and `cargo run --release -p rndr_motion_ui -- level.motion.json` opens it. Without a file
the studio shows a few scenes to start from.

## In a browser

See `examples/web-game`. There are no files to open there, so hand `Player::read` the
text of a level.
