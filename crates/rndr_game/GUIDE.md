# Making a co-op fighting game with rndr_game

This is for someone, a person or an agent, who has never seen this toolkit. It goes from an
empty folder to a game that two people play on one computer. What is here is enough for that.
All of the code in it is compiled by the tests.

- `examples/co_op_brawl.rs` is a whole game of this kind in one file, made of simple shapes.
  Start from a copy of it. Run it with
  `cargo run --release -p rndr_game --example co_op_brawl`.
- `cargo doc -p rndr_game --open` has everything else. `Level` is what you build, `Player`
  has the rules, and `Play` is the game while it is played: what it can
  tell and do is all there.

## Set up

```toml
[package]
name = "my_brawl"
version = "0.1.0"
edition = "2021"

[dependencies]
rndr_game = { git = "https://github.com/EntasisLabs/rndr" }

# Files are read and pictures drawn far faster with these, also in tests.
[profile.dev.package."*"]
opt-level = 2
```

A path to a copy of the repository works as well: `{ path = "../rndr/crates/rndr_game" }`.
Linux needs `apt install libasound2-dev libudev-dev` first. Play it with
`cargo run --release`. Keep files that you load in the project, such as in `assets/`, and
name them from there: `cargo run` starts in the folder of the package.

## How it fits together

1. A `Level` is a place with who and what is in it. Nothing moves yet.
2. `level.play("Title")` makes a `Player` of it. On that you say what the keys do and what the
   rules are, with closures.
3. `.run()` opens the window. `.rehearse()` plays it without one, for tests and pictures.

Walking, running, jumping, punching, blocking, hits, health, enemies who come after the heroes,
the camera, the health bars, sounds, the pause and gamepads are there already.

A place is `[x, y, z]` in metres, with Y up and the floor at 0. Heroes look along +Z at first.
**+X is to the left** of someone who looks along +Z. Someone made of shapes is 2 high.

## Two heroes

```rust,no_run
use rndr_game::prelude::*;

let mut level = Level::new();
let ann = level.hero();
level.name(ann, "Ann");
level.start_at([1.0, 0.0, 0.0]);
let bo = level.add_hero([-1.0, 0.0, 0.0]);
level.name(bo, "Bo");
level.enemy([0.0, 0.0, 9.0]);

level
    .play("Two friends")
    .on_start(|game| {
        // How far the camera is from the middle of them: 5 up and 10 back.
        game.view_from(Some(Vec3::new(0.0, 5.0, -10.0)));
        for hero in game.heroes() {
            let strength = Strength { health: 10.0, ..Strength::default() };
            game.set_strength(hero, strength);
        }
    })
    .run();
```

Every hero is a player, in the order they were added. Up to two can share a keyboard, and more
can play with gamepads. A gamepad goes to the last hero first, so with one of them player 1 has
the keyboard, and with two nobody needs it. Someone who plays alone can use any of the keys.

| | Player 1 | Player 2 | Gamepad |
| --- | --- | --- | --- |
| go | WASD | arrows | left stick, arrows |
| run | Shift | H | stick all the way |
| jump | Space | J | bottom button |
| punch | F, click | K | left button, right trigger |
| block | Q | L | left bumper or trigger |

All of them share the camera, and nobody gets so far away that they leave the picture. For a
game seen from the side, use `view_from(Some(Vec3::new(-9.0, 3.0, 0.0)))` and have the level go
along Z.

Heroes can't hit each other unless `game.set_rivals(true)`, which makes it one against the
other.

## Keys and attacks of your own

```rust,no_run
use rndr_game::prelude::*;

/// `animation` is a word in the name of the animation to show.
const SLASH: Attack = Attack {
    animation: "slash",
    damage: 2.0,
    // Seconds until it hits, and until it is over.
    starts: 0.35,
    lasts: 0.8,
    // In heights of who hits.
    reach: 0.9,
    push: 1.5,
    all_around: false,
};

Level::new()
    .play("Slash")
    .action("slash", [KeyCode::Letter('e'), KeyCode::Letter('i')], PadButton::North)
    .action("open", [KeyCode::Letter('g'), KeyCode::Letter('u')], PadButton::East)
    .on_press("slash", |game, who| {
        game.attack(who, SLASH);
    })
    .on_press("open", |game, who| {
        let Some(chest) = game.find("Chest") else { return };
        let near = |at: Vec3| game.feet_of(who).is_some_and(|feet| feet.distance(at) < 2.0);
        if game.place_of(chest).is_some_and(near) {
            game.remove(chest);
            game.heal(who, 5.0);
            game.say("Something to eat!");
        }
    })
    .run();
```

`action` takes a name, a key for each player and a button on every gamepad. The screen tells the
players about it. The name of one that is there already, such as `"punch"`, gives that one other
keys. `Attack::punch()`, `kick()` and `spin()` are ready to use or to change, and
`set_punch(who, attack)` is what the punch button does, or what an enemy hits with.
`game.is_held(who, "slash")` says whether it is held down.

`attack` returns whether they do it. Nobody does who is in the middle of another attack, is hurt
or guards. To have it cost something, look at your own number first (see below).

## Health, lives and helping each other up

- Everyone starts with a `Strength` of 1 health, except that an enemy takes two punches. Set it in
  `on_start` for the heroes, and after `spawn` for enemies. `damage` and `speed` are times what
  they would be.
- A hero with more than 1 health has a bar at the top. Hurt enemies have a small one above them.
- `hurt`, `heal`, `health` and `strength` do what they say. Blocking keeps most of a hit from
  ahead off.
- Someone without health left falls, which costs one of the lives that all share. They get up
  again after a while if there are any. `game.set_lives(Some(4))` sets them, and `None` is
  without end.
- `game.revive(friend)` has someone get up at once, where `game.is_down(friend)` says they lie.

## Enemies in waves, and a boss

Put one of each kind in the level and `hold` it. It isn't there then, but can be `spawn`ed as
often as you like, with its animations and with what is in its hands.

```rust,no_run
use rndr_game::prelude::*;

let mut level = Level::new();
let thug = level.enemy([0.0, 0.0, 9.0]);
level.name(thug, "Thug");
level.hold(thug);

level
    .play("Waves")
    // Without this it is won as soon as the first wave is beaten.
    .on_start(|game| game.keep_going())
    .each_step(|game| {
        if !game.enemies().is_empty() || game.score().phase != Phase::Playing {
            return;
        }
        let wave = game.number("wave") + 1.0;
        game.set_number("wave", wave);
        if wave > 3.0 {
            game.win();
            return;
        }
        game.banner(format!("Wave {wave}"));
        game.show("Wave", wave);
        let thug = game.original("Thug").expect("it is in the level");
        for n in 0..wave as usize * 2 {
            let place = Vec3::new(n as f32 * 1.5 - 4.0, 0.0, 9.0);
            let Some(new) = game.spawn(thug, place) else { break };
            game.set_strength(new, Strength { health: 3.0, ..Strength::default() });
            // It comes for the heroes at once, and not only when it sees them.
            game.rouse(new);
        }
    })
    .run();
```

`set_number` and `number` remember things by a name, and forget them when the game starts over.
A variable that a closure keeps doesn't, so reset those in `on_start`.

A boss is an enemy with `level.resize(boss, 3.0)` to make it 3 high, a lot of health, a
`set_punch` of its own, and `game.show_health(boss, "The boss")` for a bar at the top.
What a rule of yours should have it do now and then, such as a slam or calling for help, goes in
`each_step` with `attack` and `spawn`, by a number that says when.

## What to do when

| On `Player` | Is asked |
| --- | --- |
| `on_start(\|game\| ..)` | when a level starts, and each time it starts over |
| `each_step(\|game\| ..)` | all the time. `game.passed()` says how long it was |
| `on(PlayEvent::Beaten, \|game\| ..)` | each time that happens |
| `when(PlayEvent::Beaten, \|game, what\| ..)` | the same, with `what.at`, the place, and `what.who` |
| `on_press("kick", \|game, who\| ..)` | when a player presses it |
| `on_choice(\|game, question, answer\| ..)` | when a question of `game.ask` was answered |

There can be several of each. The events for fights are `Struck` and `Beaten` for enemies, and
`Hit`, `Blocked`, `Hurt` (which cost a life) and `Revived` for heroes. `Won` and `Lost` end it.

To tell the players something there are `say` (small, for a while), `banner` (large), `show` (a
count that stays), `ask` (a menu, and the game waits), `make_sound` and `shake`. People can also
[talk](#people-who-talk), and [the rest of the screen](#what-shows-on-screen) is yours too.

## What shows on screen

Without a word from you there are the names and health of the heroes, the lives, whatever `show` and
`show_health` were given, and the keys at the start. With `.hud(..)` you say yourself what goes
where. It is asked all the time, and only says how things are *now*:

```rust
use rndr_game::prelude::*;

let mut level = Level::new();
let teo = level.hero();
let nix = level.add_hero([1.5, 0.0, 0.0]);
let boss = level.enemy([0.0, 0.0, 9.0]);

let game = level
    .play("With a HUD")
    .look(HudLook::arcade())
    .action("kick", [KeyCode::Letter('e'), KeyCode::Letter('i')], PadButton::East)
    .action("super", [KeyCode::Letter('t'), KeyCode::Letter('p')], PadButton::RightTrigger2)
    .hud(move |game, hud| {
        let charge = game.number("charge");
        hud.put(HudSpot::TopLeft, HeroCard::of(game, teo).power(charge));
        hud.put(HudSpot::TopRight, HeroCard::of(game, nix));
        hud.put(HudSpot::Top, Clock::new(99.0 - game.score().seconds));
        hud.put(
            HudSpot::BottomLeft,
            Moves::new(0)
                .slot(Slot::new(Sign::Boot, "kick").waits(game.number("kick in"), 3.0))
                .slot(Slot::new(Sign::Flame, "super").full(charge)),
        );
        if let Some(bar) = BossBar::of(game, boss) {
            hud.put(HudSpot::Bottom, bar.title("Owner of the docks").parts(4));
        }
        if let Some(at) = game.feet_of(nix).filter(|_| game.is_down(nix)) {
            hud.mark(at, Mark::new(Sign::Aid).words("Nix"));
        }
        hud.hits();
    });
```

Everything that moves does so by itself: a bar shows what was just lost and then drains, a number
jumps when it grows, a move flashes when it is ready, and parts slide in, and away while people talk.

| Part | Is |
| --- | --- |
| `HeroCard` | a face or a letter, a name, health and `power`. Also `lives`, and a `badge` for poison or a shield |
| `BossBar` | a wide bar with a name, a `title` and `parts` |
| `Moves` | what a player can do, with how long it `waits`, how many are `left` or how `full` it is |
| `Combo` | hits in a row, and how much time is `left` for the next |
| `Clock`, `Count`, `Meter` | a time, a number with a sign or a name, and a bar with a name |
| `Goals` | what there is to do, with a tick or a count for each |
| `Radar` | who and what is `around`, from above |
| `KeyTip` | a key and what it does: "**G** Help them up" |
| `MiniMap` | the level from above with its walls and paths, everyone in it, a `route` and signs. `.large()` is one for the middle of the screen, `.north_up()` doesn't turn |
| `Compass` | which way the camera looks, with signs for places |
| `Ammo` | shots, what is `spare`, and how far it `loads` |
| `News` | what `game.add_news("found", "A rusty key")` said a moment ago: a kill feed, or what was found |
| `Bag` | what someone has: a row, or a whole bag with `.across(6)`. In it are `BagItem`s with a sign or a picture |
| `Rank` | a level, and how far it is to the next |
| `Dial`, `Board` | a dial with a needle, and who is how far in a race |
| `Chat`, `Letter` | messages on a phone, and paper to read |
| `Drawn` | whatever you paint yourself |

- `HudSpot` is one of nine places. Several parts in one go below each other, or beside each other if
  they are small.
- `Moves` and `KeyTip` take the name of an `action`, and show the key of that player, or the button
  while they play with a gamepad.
- `mark` puts a sign at a place in the level. When that isn't in view, an arrow at the side says
  where it is, and how far.
- `hits` has the damage fly off whoever takes it, and `edge` colours the edges of the screen.
- `HudLook::arcade()` is slanted and glows, `clean()` is round and quiet, `legend()` has the
  letters and gold of an old tale, `visor()` is light on the glass of a helmet, and `cozy()` is soft and
  sweet. `hud.look(..)` changes it while the game goes on. Questions, talks, the pause and the end look the same way. All of its
  colours and fonts can be changed: `HudLook { gold: Color::rgb(1.0, 0.4, 0.7), ..HudLook::arcade() }`.
- A face is `HeroCard::of(game, teo).picture(&face)`, with `Picture::new(include_bytes!("teo.png"))`
  made once, outside of the closure.
- `hud.usual(game)` puts there what shows without any of this, to add to it.

**To aim**, `hud.aim(Crosshair::cross())` has something in the middle: `dot`, `ring` and `scope` are
others. `game.aimed_at(40.0)` is the enemy there, when nothing is in front of them. The crosshair says by
itself when someone is hit, and `hud.danger(place)` shows which way a hit came from:

```rust
use rndr_game::prelude::*;

let game = Level::new()
    .play("A shooter")
    .on_start(|game| game.set_perspective(PerspectivePreset::first_person()))
    .on_press("punch", |game, _| {
        if let Some(enemy) = game.aimed_at(40.0) {
            game.hurt(enemy, 1.0, Vec3::ZERO);
        }
    })
    .hud(|game, hud| {
        let someone = game.aimed_at(40.0).is_some();
        hud.aim(Crosshair::cross().spread(0.1).on(someone));
    });
```

**To tell a story**, `hud.title(Title::new("The docks").above("Chapter one"))` has large words on a
dark screen for as long as it is called, and `hud.cinema()` the dark bars of a film. The rest makes
room for them and comes back after that.

**Anything of the UI kit** goes in the same places, and is laid out with the rest. Add `rndr_kit`
to the dependencies, from the same place as `rndr_game`. `PlayerAct::Press` does what the key of an
action would:

```rust,ignore
use rndr_kit::{Button, IntoView};
// ..
hud.put(HudSpot::Right, Button::new("Shop").on_press(PlayerAct::Press("shop".into())).into_view());
```

**Without code**, a HUD is a file. The studio makes one: `cargo run --release -p rndr_motion_ui`, then
**Game HUD**, where parts are dragged to their places over a game. An agent can write the same file, and
[HUDS.md](../rndr_motion_ui/HUDS.md) says all that can be in it. The game shows it, and what is changed in the
file is there while it runs:

```rust,no_run
use rndr_game::prelude::*;

Level::new()
    .play("My game")
    .each_step(|game| game.set_number("power", 0.6))
    .hud_file("huds/fight.hud.json")
    .run();
```

`{power}` in the file is the number that the game gave. To have the file in the program, read it with
`HudDesign::from_json(include_str!(..))` and give it to `.design(..)`.

The `co_op_brawl` example has a whole HUD. `-- clean` and `-- legend` after its command show it in the
other looks. `five_games` has a shooter, an adventure, a story, a race and a farm, each with a HUD of its
own in one function. Tab goes from one to the next.

## Characters, weapons and scenery from files

```rust,no_run
use rndr_game::prelude::*;

fn main() -> Result<(), String> {
    let mut level = Level::with_hero("assets/knight.glb")?;
    let knight = level.hero();
    let mage = level.add_hero_from("assets/mage.glb", [-1.5, 0.0, 0.0])?;
    let skeleton = level.enemy_from("assets/skeleton.glb", [0.0, 0.0, 9.0])?;
    level.name(skeleton, "Skeleton");
    level.hold(skeleton);
    // Animations can be in files of their own, with one or many in each.
    for who in [knight, mage, skeleton] {
        level.learn(who, "assets/animations/movement.glb")?;
        level.learn(who, "assets/animations/fighting.glb")?;
    }
    level.give(knight, "assets/sword.glb", Hand::Right)?;
    level.give(knight, "assets/shield.glb", Hand::Left)?;

    for x in -3..=3 {
        level.prop("assets/wall.glb", [x as f32 * 3.0, 0.0, 12.0])?;
    }
    let barrel = level.prop("assets/barrel.glb", [4.0, 0.0, 6.0])?;
    level.role(barrel, Role::Loose);
    level.invisible([10.0, 0.0, 4.0], [1.0, 6.0, 20.0]);

    level.sound(Moment::Music, "assets/fight.mp3")?;
    level.sound(Moment::On(PlayEvent::Struck), "assets/hit.wav")?;
    level.sound_called("roar", "assets/roar.wav")?;
    level
        .play("Knights")
        .on_start(|game| game.make_sound("roar", None))
        .run();
    Ok(())
}
```

**Models** are `.glb`, `.gltf` or `.fbx`. A picture or a `.bin` file that a model names is looked
for next to it, in a folder `Textures` there, and in a folder next to that one, so keep files
together as their pack has them. A `.glb` that was compressed for the web (Draco or meshopt)
can't be read, which the error says. `.obj` can't either.

**Characters** need a skeleton. Those from KayKit, Quaternius and Mixamo work. Characters without
one, as in many small packs, can only stand there like a statue: use them for scenery.

**Animations** are found by the words in their names:

| Used for | Words |
| --- | --- |
| going around | `idle`, `walk`, `run`, `jump` |
| the punch button, and enemies | `punch`, or else `attack` or `hit` |
| blocking | `block` or `guard` |
| getting hit | `react`, `receive`, `hurt`, `get`, or just `Hit` |
| an `Attack` | what its `animation` says, such as `"slice"` or `"spin"` |
| `game.perform(who, "cheer")` | the word that is given |

`_`, `-` and capitals don't matter. The simplest name with the word in it is taken, so be exact
if there are many: `"1h attack chop"`. A file with one animation without a name goes by the name of
the file, as from Mixamo: `walk.fbx`. The animations and the character should be from the same
pack, or both from Mixamo. Without an `idle`, `walk` or `run`, the character stands stiffly. Who
is made of shapes needs none. When an attack has no animation, it looks like a punch.
`game.missing()` tells which ones for going around the first hero hasn't got.

**Sizes.** A file counts in metres. One whose longest side isn't between 0.2 and 30 m is made 1.8 m
long instead, as it was probably in other units. `level.resize(id, 2.0)` makes anything 2 high.

**In the way.** What is made with `prop` is solid like the box around it. An archway would be shut:
make it `Role::Scenery`, and put `invisible` walls where it should be solid. Floor tiles go a
little down, so that their upper side is at 0.

**Weapons** are only seen. How far someone hits is the `reach` of the attack.
When one points the wrong way, `level.adjust(sword, [90.0, 0.0, 0.0], 1.0)` turns it in the hand.

**Sounds** are `.wav`, `.mp3` or `.m4a`, but not `.ogg`. Every moment has a sound already, which
`sound` takes the place of.

### People of your own

The studio makes them: `cargo run --release -p rndr_motion_ui`, then **People** in the library and
**Make a person**. Sliders change their body and face, and they wear what you give them.
They blink, look around and frown when they hit, and their hair swings.
**Realistic** has strands of hair and skin to see from near; **Simple** is lighter, for a crowd.
**Save a file…** writes a `.glb` that `with_hero`, `add_hero_from` and `enemy_from` take like any other. It
has the moves idle, walk, run, jump, punch, kick, spin, slash, slam, block, hurt and cheer
already, and animations from Mixamo fit too. Add the file with **Add a model…** and press **Change
this character** to go on where you left off. `rndr_character` makes the same people in code.

Someone can change their clothes while the game goes on. Save the same person twice, with other
clothes and hair but the same body, and keep both at hand:

```rust,no_run
use rndr_game::prelude::*;

fn main() -> Result<(), String> {
    let level = Level::with_hero("assets/nix.glb")?;
    let nix = level.hero();
    let looks = ["assets/nix.glb", "assets/nix-jacket.glb"].map(Model::open);
    let [plain, jacket] = looks.map(|look| look.map(std::sync::Arc::new));
    let looks = [plain?, jacket?];
    level
        .play("Dressing up")
        .action("change", [KeyCode::Letter('c')], PadButton::North)
        .on_press("change", move |game, _| {
            let next = 1.0 - game.number("look");
            game.set_number("look", next);
            game.wear(nix, &looks[next as usize]);
        })
        .run();
    Ok(())
}
```

`wear` keeps their health, what they do and what is in their hand. It says `false`, and changes
nothing, when the body is another one.

### What to gather

For a game like this: two or more characters with a skeleton, two or three kinds of enemy and a
boss, animations for all of them (idle, walk, run, jump, two or three attacks, block, getting hit),
a few weapons, walls, a floor and some barrels or crates, music, and sounds for hits. KayKit's
Adventurers, Skeletons, Character Animations and Dungeon packs are free (CC0) and fit each other.
Keep the licence of each pack with its files.

## Shapes of your own

Beside `Shape::Cube` and the others, a shape can be made of a flat outline, which is pulled thick
or spun round. **Make a shape** in the editor draws one. In code it looks like this:

```rust
use std::sync::Arc;

use rndr_game::prelude::*;
use rndr_game::{Corner, Form, Make, Sketch};

let mut level = Level::new();
let sketch = Sketch {
    outline: [[0.0, 0.0], [2.0, 0.0], [1.0, 1.5]].map(Corner::sharp).into(),
    holes: Vec::new(),
    make: Make::Standing,
    thick: 0.5,
    soft: 0.2,
};
let form = Form::new(sketch).expect("no lines cross");
let shape = Shape::Made(Arc::new(form));
let roof = Object::new(shape, "Roof", Color::rgb(0.8, 0.3, 0.2));
level.add(roof, [0.0, 0.0, 6.0]);
```

`Make::Lying` lays it down, and `Make::Spun` spins what is to the right of 0. People bump into it
and stand on it as it is, and go through a hole that is large enough.

## Dark rooms and lamps

`dark` takes the sun away, and `light` hangs up a lamp, a spot or a panel that shines:

```rust
use rndr_game::prelude::*;

let mut level = Level::new();
level.dark(0.015);
let warm = Color::rgb(1.0, 0.72, 0.42);
let place = Vec3::new(0.0, 2.8, 2.0);
// How strong it is, and how far it reaches.
level.light(LocalLight::point(place, warm, 7.0, 11.0));

// A light is not a thing to see, so give it a bulb.
let mut bulb = Object::new(Shape::Sphere, "Bulb", warm);
bulb.scale = Track::new(Vec3::splat(0.2));
bulb.look = Some(Look { glow: 0.9, ..Look::default() });
bulb.role = Role::Scenery;
level.add(bulb, place);
```

`LocalLight::spot` shines one way, and `LocalLight::area` is a panel.

**Shadows** are there by themselves. A shape that glows doesn't hold back the light that is in it or
right beside it. Other things around a light do, such as a lantern from a file: hang the light
under it, or end it with `.without_shadows()`, which is also for a weak light that only makes a
corner less dark.

There is room for the shadows of six lamps at once, or of more when some are spots. Those that are
strong and near what the camera looks at come first, and the shadows of others fade out. Lamps
where nothing moves cost little; many of them around a crowd cost the most.

**Moving and failing lamps** are changed for each picture, in the order they were hung up:
`.on_scene(|game, scene| scene.lights[0].intensity *= 0.2)`. The `corridor` example has some:
`cargo run --release -p rndr_game --example corridor`.

## People who talk

`talk` has people say something to each other while the game waits. Heroes stand still, enemies hold
back, and the camera shows whoever speaks:

```rust
use rndr_game::prelude::*;

let mut level = Level::new();
let teo = level.hero();
let nix = level.add_hero([1.5, 0.0, 0.0]);
let boss = level.enemy([0.0, 0.0, 12.0]);
for (who, name) in [(teo, "Teo"), (nix, "Nix"), (boss, "The Boss")] {
    level.name(who, name);
}

let game = level
    .play("Talk")
    .on_start(move |game| {
        game.talk([
            Line::new(teo, "You came!").feeling(Feeling::Happy),
            Line::new(nix, "Somebody has to keep you out of trouble."),
            Line::new(boss, "How sweet.").feeling(Feeling::Angry),
        ]);
    })
    // When all of it was said.
    .on(PlayEvent::Talked, move |game| {
        game.rouse(boss);
    });
```

The name and the words show at the bottom. A line stays for as long as it takes to read, and Enter,
a click or any button goes on sooner. Whoever speaks looks at who spoke before, and `.to(boss)` has
them say it to someone else. For something in the middle of a fight, `game.chat([..])` does the same
while everyone goes on playing.

**With a voice** the line lasts as long as the recording, and the mouth follows it:

```rust,ignore
level.sound_called("came", "voices/you_came.wav")?;
// ..
Line::new(teo, "You came!").voice("came")
```

Without one, the mouth goes by the letters. Several talks in one level are told apart by a number of
yours, as in the `talk` example: `cargo run --release -p rndr_game --example talk`.

**Faces** move when a file has shapes for that. People from `rndr_character` do, and so do those with
the usual names of iPhones, VRM, Oculus or Mixamo. A bone called `jaw` works too. Anyone else, and
those made of simple shapes, nods along. Everybody with a head looks at whoever speaks.

## Several levels

```rust,no_run
use rndr_game::prelude::*;

let street = Level::new();
let roof = Level::new();
street
    .play("Two places")
    .then(roof)
    .on_start(|game| {
        let name = ["The street", "The roof"][game.level()];
        game.banner(name);
    })
    .run();
```

Winning one goes on to the next. All rules go for every level, and `game.level()` says which one
it is, from 0. `game.go_to(1)` goes to one directly.

## Try it without a window

An agent can't hold a gamepad, and doesn't need to. `rehearse` plays the same game, with the same
rules and keys, as fast as the computer can:

```rust
use rndr_game::prelude::*;

let mut level = Level::new();
level.add_hero([2.0, 0.0, 0.0]);
let mut game = level.play("Test").rehearse();
let before = game.game().feet().z;
game.hold(0, "up");
game.press(1, "jump");
game.wait(1.0);
game.let_go(0);
assert!(game.game().feet().z > before + 1.0);
assert_eq!(game.game().heroes().len(), 2);
```

Players are counted from 0. `game()` is the `Play`, to look at. `change` does something to it as a
rule would, such as hurting all enemies to get to the next wave. `choose` answers a question,
`again` presses **Play again** or **Next level**, and `words` is all that is written on screen.

`game.picture("look.png")` saves what the screen shows. **Look at those pictures**, from the start,
in a fight and at the end: that is how to see that a character floats, a sword points backwards
or a wall hides the heroes. It needs a graphics driver. On a server without a graphics card,
`apt install mesa-vulkan-drivers` has one that does without.

## When something is wrong

| What happens | Why |
| --- | --- |
| The game is won after the first wave | `keep_going()` is missing in `on_start` |
| `spawn` returns `None` | `find` doesn't know what is held. Use `original` |
| An enemy stands about | It hasn't seen anyone. Use `rouse` |
| An attack looks like a punch | No animation has that word in its name, or `learn` is missing |
| A hit comes before or after the animation shows it | Change `starts` of the attack |
| Someone slides around stiffly | The file has no `walk` or `run`, or it is for another skeleton |
| Heroes can't get past something | It is solid like a box. Give it `Role::Scenery` |
| Nobody can be hurt right after a hit | A hero can't for a moment, so that they get away |
| Someone talks with their mouth closed | The file has no shapes for a face |
| A thing goes see-through | It hides a hero from the camera. `game.hides()` says which one, and what of them |
| It is slow | Use `cargo run --release` |

## What it can't do

- Playing together over a network. It is for one computer.
- Collisions with the exact shape of a model, or slopes and stairs in one. They are boxes, though
  `Piece::Ramp` and `Piece::Stairs` can be walked on.
- Picking up and swapping weapons while it is played. A character who is `spawn`ed has what they
  were given in the level. Thrown things can be made with `add` and `move_to`.
- People who only stand about, such as a shopkeeper. A `prop` can talk, but stands as it does in its
  file, without an animation.
- Menus with pictures. `ask` has a title and some answers.
