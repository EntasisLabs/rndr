# How to write a HUD

A HUD is a file whose name ends with `.hud.json`. It says what shows over a game, where, and which
values of the game it shows. The studio opens and writes it, a game loads it, and anyone or any
agent can write one:

```json
{
  "look": "arcade",
  "parts": [
    { "part": "hero", "at": "top left", "power": "{power}" },
    { "part": "clock", "at": "top", "seconds": "99 - {seconds}", "name": "Round {round}" },
    { "part": "count", "at": "top right", "sign": "coin", "value": "{coins}" },
    { "part": "words", "at": "bottom", "words": "Hurry!", "show": "{seconds} > 80" },
    { "part": "hits" }
  ],
  "try": { "power": 0.6, "round": 2, "coins": 12, "seconds": 52 }
}
```

## Look at it

```sh
cargo run --release -p rndr_motion_ui -- fight.hud.json --check
cargo run --release -p rndr_motion_ui -- fight.hud.json --picture fight.png
cargo run --release -p rndr_motion_ui -- fight.hud.json
```

The first says all that is wrong, one thing a line, and exits with 1 then. The second also draws a
picture of it over a game. The third opens it in the studio. When someone else writes the file while it
is open there, the change shows at once.

An agent that makes one writes the file, checks it, looks at the picture, and goes on until it is
right. [`huds`](huds) has six to start from: a fight, a shooter, an adventure, a race, a farm and a story.

## Use it in a game

```rust,ignore
let player = level.play("My game").hud_file("huds/fight.hud.json");
```

While the game runs, a change in the file is there at once. For a game that is given to others, have it
in the program:

```rust,ignore
let hud = HudDesign::from_json(include_str!("../huds/fight.hud.json")).expect("the HUD is right");
let player = level.play("My game").design(hud);
```

A game gives a value by its name, with `game.set_number("power", 0.6)`, or words with
`game.show("place", "The docks")`. What it doesn't give is empty, and a bar of it isn't there. `HudDesign::needs` lists
those that a design shows and the game has to give.

More than one design, or a part made in code besides, goes into `hud`:

```rust,ignore
.hud(move |game, hud| {
    hud.design(&fight, game);
    hud.put(HudSpot::Right, my_part(game));
})
```

A scene that has its own HUD, made with **HUD** in the studio, shows it by itself.

## About every part

- `at`: `top left`, `top`, `top right`, `left`, `middle`, `right`, `bottom left`, `bottom` or
  `bottom right`. Parts in one place go below each other, or beside each other if they are small, in
  the order of the file.
- `off`: `[x, y]`, how far from there in points. It isn't in line with others then. A window is about
  1280 by 800 points large.
- `size`: from 0.3 to 4. By itself it is 1.
- `behind`: `true` has it below other parts.
- `show`: when it is there, such as `"{health} < 0.3"`. Without it, always.

Leave out what isn't needed. A part without a setting is as it is by itself.

## Values

A **value** is a number, or a text with names in `{}` and `+`, `-`, `*`, `/` and `()`: `"{shots}"`,
`"99 - {seconds}"`. In a **text** the names are filled in: `"Round {round}"`.

`show` compares, with `<`, `>`, `<=`, `>=`, `=` and `!=`, and joins with `and`, `or` and `not`:
`"{boss} and not {talking}"`. A name alone is a yes when it is there and isn't 0.

These are there by themselves:

<!-- values -->

- `{health}`: of the first player, from 0 to 1. {health 2} is that of the second, and so on
- `{name}`: what the first player is called. {name 2} is the second, and so on
- `{players}`: how many play
- `{down}`: how many of them are knocked out
- `{coins}`: how many were taken
- `{all coins}`: how many there are
- `{beaten}`: how many enemies were beaten
- `{all enemies}`: how many there are, with those that were beaten
- `{enemies}`: how many are left
- `{lives}`: how many are left
- `{seconds}`: how long the game has gone on
- `{time}`: the same as 1:05
- `{level}`: which level it is, from 1
- `{boss}`: what the enemy is called whose health shows
- `{boss health}`: how much of it is left, from 0 to 1
- `{aimed at}`: what the enemy is called in the middle of the view
- `{talking}`: 1 while someone talks and the game waits
- `{won}`: 1 once the game is won
- `{lost}`: 1 once it is lost

<!-- end of values -->

`{to Door}` is how many metres it is from the first player to what is called `Door` in the scene.

`"try"` has values to look at it with, without the game. They count in the studio and in pictures, and
never in a game.

## Signs

<!-- signs -->

`heart`, `star`, `coin`, `skull`, `fist`, `boot`, `spin`, `sword`, `shield`, `flame`, `bolt`, `snow`, `crown`, `potion`, `key`, `bomb`, `aid`, `person`, `flag`, `clock`, `alert`

<!-- end of signs -->

## Look

`"look"` is `arcade`, `clean`, `legend`, `visor` or `cozy`, or one of these with changes:

```json
{
  "look": {
    "base": "clean",
    "shape": "slanted",
    "font": "Fredoka Light",
    "gold": "#ff66aa",
    "glow": 0.5
  },
  "parts": [
    { "part": "words", "at": "top", "words": "Tonight", "color": "gold" }
  ]
}
```

- `shape`: `slanted`, `round` or `cut`.
- `font` for names and numbers and `small font` for texts: any font on the machine.
- `capitals`: `true` or `false`.
- `glow` and `sways` (with the camera): from 0 to 1.
- The colours below. One that goes from a first to a second is a list of both.

These fonts are always there:

<!-- fonts -->

`Barlow Condensed ExtraBold`, `Barlow Condensed`, `Inter`, `Cinzel`, `Chakra Petch`, `Chakra Petch SemiBold`, `Fredoka Light`

<!-- end of fonts -->

A **colour** of a part is `"#rrggbb"`, or one of the look by its name:

<!-- colours -->

- `health`: Health
- `low`: Little left
- `foe`: Enemies
- `power`: Power
- `gold`: Gold
- `players`: Players
- `ink`: Words
- `faint`: Small words
- `back`: Behind
- `edge`: Edges
- `lost`: Just lost

<!-- end of colours -->

## Pictures

`"pictures"` gives a file a name. It is looked for beside the HUD, and is a PNG, JPEG or WebP:

```text
"pictures": { "ann": "faces/ann.png" },
"parts": [{ "part": "hero", "at": "top left", "picture": "ann" }]
```

## Parts

<!-- parts -->

### Fights

**`hero`** A player: their face, name and health. The health is that of the game.

- `player` (1 to 4, or else 1): Which one, from 1. Without that many it doesn't show
- `name` (text): Without one it is what they are called in the scene
- `picture` (picture): Without one there is a sign or a letter
- `sign` (sign): In place of a face
- `power` (value): A second bar, from 0 to 1
- `lives` (value): As hearts, up to 5
- `color` (colour): Without one it is that of the player
- `badges` (list, of a badge each): What goes on with them for a while, such as being on fire
  - `sign` (sign): Sign
  - `left` (value): From 0 to 1. At 0 it is gone

```json
{
  "part": "hero",
  "at": "top left",
  "power": "{power}"
}
```

**`boss`** The health of an enemy, all across. It is there while the game shows that of one, with show_health.

- `name` (text): Without one it is what the game calls them
- `title` (text): Such as "Lord of the docks"
- `parts` (1 to 10, or else 1): Marks that cut the bar

```json
{
  "part": "boss",
  "at": "bottom",
  "title": "Lord of the docks",
  "parts": 3
}
```

**`moves`** What a player can do, each with its key or button.

- `player` (1 to 4, or else 1): Which one, from 1. Without that many it doesn't show
- `moves` (list, of a move each): Moves
  - `sign` (sign): Sign
  - `action` (action): What the game calls it. Its key shows below
  - `waits` (value): Until it can be used again
  - `of` (value): How many seconds that was at first
  - `full` (value): From 0 to 1. Once it is full, it shines
  - `left` (value): How many left

```json
{
  "part": "moves",
  "at": "bottom left",
  "moves": [
    { "sign": "fist", "action": "punch" },
    { "sign": "shield", "action": "block" },
    { "sign": "boot", "action": "jump", "waits": "{kick waits}", "of": 3 }
  ]
}
```

**`combo`** Hits in a row. With less than two there is nothing to see.

- `hits` (value): Hits
- `left` (value): For the next one, from 0 to 1
- `cheers` (text): In place of "Nice", "Great" and so on

```json
{
  "part": "combo",
  "at": "left",
  "hits": "{combo}",
  "left": "{combo time}"
}
```

**`ammo`** Shots that are left.

- `name` (text): Of the weapon
- `now` (value): Shots
- `of` (value): How many it takes
- `spare` (value): How many more there are
- `loads` (value): How far that is, from 0 to 1. At 0 or 1 it doesn't

```json
{
  "part": "ammo",
  "at": "bottom right",
  "name": "Pulse rifle",
  "now": "{shots}",
  "of": 24,
  "spare": "{spare}"
}
```

### Numbers

**`count`** A number or a word, which jumps when it changes. Several go beside each other.

- `sign` (sign): Sign
- `name` (text): Before the number
- `value` (text): Such as "{coins} of {all coins}"

```json
{
  "part": "count",
  "at": "top",
  "sign": "coin",
  "value": "{coins}"
}
```

**`meter`** A bar for anything that fills up or runs out.

- `name` (text): Name
- `sign` (sign): Sign
- `value` (value): Shows
- `of` (value): Without it that is 1
- `color` (colour): Colour

```json
{
  "part": "meter",
  "at": "bottom left",
  "name": "Fuel",
  "sign": "flame",
  "value": "{fuel}",
  "of": 100
}
```

**`clock`** Time that is left, in large numbers. The last ten seconds are red.

- `seconds` (value): Seconds left
- `name` (text): Above it, such as "Round 2"

```json
{
  "part": "clock",
  "at": "top",
  "seconds": "{time left}",
  "name": "Round 1"
}
```

**`rank`** Which level someone is, and how far it is to the next.

- `level` (value): Level
- `value` (value): How much of the next one there is
- `of` (value): Without it that is 1
- `name` (text): Such as "Wanderer"

```json
{
  "part": "rank",
  "at": "top left",
  "level": "{rank}",
  "value": "{xp}",
  "of": 100,
  "name": "Wanderer"
}
```

**`dial`** A dial with a needle, for speed.

- `value` (value): Shows
- `of` (value): Without it that is 100
- `unit` (text): Such as "km/h"
- `gear` (text): Below that, large
- `hot` (0 to 1, or else 1): What part of it

```json
{
  "part": "dial",
  "at": "bottom right",
  "value": "{speed}",
  "of": 200,
  "unit": "km/h",
  "gear": "{gear}",
  "hot": 0.8
}
```

### Maps

**`map`** The level from above, with everyone in it. Nobody has to draw it.

- `shape` (`map`, `radar`, `large`): A radar is round and has no walls. A large one is for the middle
- `far` (4 to 80, or else 14): To its edge
- `name` (text): Where this is
- `north` (`true`): Otherwise up is where the camera looks
- `places` (list, of a place each): Things in the scene to have a sign for
  - `thing` (name in the scene): Its name in the scene
  - `sign` (sign): On the map
  - `color` (colour): Of the sign

```json
{
  "part": "map",
  "at": "top right",
  "far": 14
}
```

**`compass`** Which way the camera looks.

- `places` (list, of a place each): Things in the scene to have a sign for
  - `thing` (name in the scene): Its name in the scene
  - `sign` (sign): On the map
  - `color` (colour): Of the sign

```json
{
  "part": "compass",
  "at": "top"
}
```

**`mark`** A sign over something in the scene. When that is out of view, an arrow says which way it is.

- `thing` (name in the scene): Its name in the scene. All with that name have one
- `sign` (sign): Sign
- `words` (text): Words
- `color` (colour): Colour
- `near` (`true`): And without how far away it is

```json
{
  "part": "mark",
  "sign": "flag",
  "words": "Here"
}
```

### Lists

**`goals`** What there is to do.

- `title` (text): Title
- `goals` (list, of a goal each): Goals
  - `words` (text): What to do
  - `done` (value): How often. Once is enough without the next one
  - `of` (value): Out of

```json
{
  "part": "goals",
  "at": "right",
  "title": "Tonight",
  "goals": [
    { "words": "Find the key", "done": "{key found}" },
    { "words": "Beat the guards", "done": "{beaten}", "of": 5 }
  ]
}
```

**`news`** What the game said a moment ago with add_news, such as who beat whom or what was found.

- `signs` (list, of a sign each): Signs
  - `kind` (text): What the game calls the kind
  - `sign` (sign): Sign

```json
{
  "part": "news",
  "at": "top right",
  "signs": [{ "kind": "found", "sign": "key" }, { "kind": "beaten", "sign": "skull" }]
}
```

**`board`** Who is how far, in a race or a match.

- `title` (text): Title
- `lines` (list, of a line each): Lines
  - `name` (text): Name
  - `value` (text): Shows
- `chosen` (value): Which one is the player, from 1

```json
{
  "part": "board",
  "at": "top left",
  "title": "Lap {lap} of 3",
  "lines": [{ "name": "Vex", "value": "first" }, { "name": "You", "value": "-{behind} m" }],
  "chosen": 2
}
```

**`bag`** What someone has with them, in a row or in several.

- `name` (text): Above it
- `places` (1 to 48, or else 5): Places
- `across` (1 to 12, or else 12): In a row
- `chosen` (value): Which place, from 1
- `items` (list, of a thing each): Things
  - `name` (text): Shows below when it is chosen
  - `sign` (sign): Sign
  - `picture` (picture): In place of a sign
  - `count` (value): At 0 it isn't there. Without it there is one
  - `color` (colour): Such as for how rare it is

```json
{
  "part": "bag",
  "at": "bottom",
  "places": 5,
  "chosen": 1,
  "items": [
    { "name": "Sword", "sign": "sword" },
    { "name": "Potion", "sign": "potion", "count": "{potions}" }
  ]
}
```

**`key`** A key or button, and what it does.

- `action` (action): What the game calls it
- `words` (text): What it does here
- `player` (1 to 4, or else 1): Which one, from 1. Without that many it doesn't show

```json
{
  "part": "key",
  "at": "bottom right",
  "action": "punch",
  "words": "Punch"
}
```

### Words and pictures

**`words`** Words by themselves.

- `words` (text): Words
- `letters` (10 to 120, or else 24): How large they are
- `font` (`large`, `small`): The one for names, or for long texts
- `color` (colour): Colour
- `plate` (`true`): On something dark

```json
{
  "part": "words",
  "at": "middle",
  "words": "Old Harrow",
  "letters": 36
}
```

**`picture`** A picture of your own, such as a logo or a frame.

- `picture` (picture): A PNG, JPEG or WebP file
- `wide` (8 to 1280, or else 200): Width
- `high` (8 to 800, or else 200): Height

```json
{
  "part": "picture",
  "at": "middle"
}
```

**`letter`** Paper to read.

- `title` (text): Title
- `words` (text): Words
- `from` (text): From

```json
{
  "part": "letter",
  "at": "middle",
  "title": "Dear Mira,",
  "words": "The door under the temple opens for whoever has the key.",
  "from": "Osk",
  "show": "{letter}"
}
```

**`chat`** Messages on a phone.

- `name` (text): With
- `picture` (picture): Face
- `messages` (list, of a message each): Messages
  - `words` (text): Words
  - `mine` (`true`): From whoever plays
- `count` (value): Without it all do
- `writes` (`true`): They are writing another one

```json
{
  "part": "chat",
  "at": "bottom right",
  "name": "Sam",
  "messages": [
    { "words": "are you there yet?" },
    { "words": "At the pier. It's too quiet", "mine": true }
  ],
  "writes": true
}
```

**`title`** Large words over a dark screen. The rest makes room for them.

- `words` (text): Words
- `above` (text): Above
- `below` (text): Below
- `dark` (0 to 1, or else 0.8): How dark

```json
{
  "part": "title",
  "words": "The harbour",
  "above": "Chapter one",
  "show": "{seconds} < 4"
}
```

### All over the screen

**`film`** Dark bars above and below, and nothing else but who speaks.


```json
{
  "part": "film",
  "show": "{film}"
}
```

**`aim`** Something to aim with, in the middle. It says by itself when an enemy is hit.

- `shape` (`cross`, `dot`, `ring`, `scope`): Shape
- `far` (0 to 200, or else 40): It is red over an enemy as near as this
- `spread` (value): How wide it is, from 0 to 1
- `fills` (value): A ring around it, from 0 to 1
- `color` (colour): Colour

```json
{
  "part": "aim",
  "shape": "cross"
}
```

**`hits`** Numbers that fly off whoever is hit.


```json
{
  "part": "hits"
}
```

**`danger`** Which way it came from when a hero is hit.


```json
{
  "part": "danger"
}
```

**`edge`** Colour that comes in from the edges, such as for danger.

- `color` (colour): Colour
- `much` (value): From 0 to 1. Without it that is 1

```json
{
  "part": "edge",
  "color": "low",
  "much": 0.7,
  "show": "{health} < 0.3"
}
```

<!-- end of parts -->
