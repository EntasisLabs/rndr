//! Five small games of quite different kinds, to see what a HUD can be: a shooter, an
//! adventure, a story, a race and a farm. Tab, or Select on a gamepad, goes to the next one.
//!
//! `cargo run --release -p rndr_game --example five_games`
//!
//! Put `-- 3` after that to start with the third one.
//!
//! What shows in each of them is in its own function: [`shooter_hud`], [`adventure_hud`],
//! [`story_hud`], [`race_hud`] and [`farm_hud`].

use std::f32::consts::TAU;

use rndr_game::prelude::*;

const SHOOTER: usize = 0;
const ADVENTURE: usize = 1;
const STORY: usize = 2;
const RACE: usize = 3;
const FARM: usize = 4;

fn main() {
    let first = std::env::args().nth(1).and_then(|n| n.parse().ok());
    game(first.unwrap_or(1)).run();
}

/// All five, which start with the one of this number.
fn game(first: usize) -> Player {
    let mut first = Some(first.clamp(1, 5) - 1);
    station()
        .play("Five games")
        .then(village())
        .then(harbour())
        .then(track())
        .then(farm())
        .action("next", [KeyCode::Tab], PadButton::Select)
        .action("use", [KeyCode::Letter('e')], PadButton::North)
        .action("map", [KeyCode::Letter('m')], PadButton::RightTrigger)
        .on_start(move |game| {
            if let Some(first) = first.take() {
                game.go_to(first);
            }
            start(game);
        })
        .on_press("next", |game, _| game.go_to((game.level() + 1) % 5))
        .on_press("punch", |game, who| {
            if game.level() == SHOOTER {
                shoot(game, who);
            }
        })
        .on_press("use", |game, _| match game.level() {
            SHOOTER => load(game),
            ADVENTURE | STORY => read(game),
            _ => {}
        })
        .when(PlayEvent::Beaten, |game, _| {
            game.add_news("beaten", "Drone down")
        })
        .each_step(|game| match game.level() {
            SHOOTER => guard(game),
            ADVENTURE => travel(game),
            RACE => race(game),
            FARM => pick(game),
            _ => {}
        })
        .on_scene(hold_blaster)
        .hud(|game, hud| match game.level() {
            SHOOTER => shooter_hud(game, hud),
            ADVENTURE => adventure_hud(game, hud),
            STORY => story_hud(game, hud),
            RACE => race_hud(game, hud),
            _ => farm_hud(game, hud),
        })
}

fn start(game: &mut Play) {
    match game.level() {
        SHOOTER => {
            game.set_perspective(PerspectivePreset::first_person());
            game.look(0.0, -game.camera().pitch);
            game.set_number("shots", MAGAZINE as f32);
            game.set_number("spare", 90.0);
            game.keep_going();
            for hero in game.heroes() {
                game.set_strength(hero, strong(12.0, 1.0));
            }
            for enemy in game.enemies() {
                game.set_strength(enemy, strong(4.0, 0.7));
            }
        }
        ADVENTURE => {
            game.set_number("potions", 3.0);
            game.keep_going();
            for hero in game.heroes() {
                game.set_strength(hero, strong(10.0, 1.0));
            }
        }
        RACE => {
            game.view_from(Some(Vec3::new(0.0, 15.0, -17.0)));
            let feet = game.feet();
            game.set_number("x", feet.x);
            game.set_number("z", feet.z);
        }
        _ => {}
    }
}

fn strong(health: f32, speed: f32) -> Strength {
    Strength {
        health,
        speed,
        ..Strength::default()
    }
}

/// Whoever is played.
fn hero(game: &Play) -> ObjectId {
    game.heroes()[0]
}

/// Something square that stands on the floor.
fn block(level: &mut Level, color: Color, at: [f32; 2], size: [f32; 3]) {
    let mut block = Object::cube("Block", color);
    block.scale = Track::new(Vec3::from_array(size));
    level.add(block, [at[0], size[1] / 2.0, at[1]]);
}

/// Something flat to walk on.
fn ground(level: &mut Level, color: Color, at: [f32; 2], size: [f32; 2]) {
    let mut ground = Object::cube("Ground", color);
    ground.scale = Track::new(Vec3::new(size[0], 0.1, size[1]));
    level.add(ground, [at[0], -0.04, at[1]]);
}

// 1. The shooter.

const MAGAZINE: u32 = 24;
/// How long it takes to load, in seconds, and how far a shot goes.
const LOADS: f32 = 1.4;
const REACH: f32 = 40.0;
const REACTOR: Vec3 = Vec3::new(6.0, 1.2, 24.0);

fn station() -> Level {
    let mut level = Level::new();
    level.sky(SkyKind::Space);
    let steel = Color::rgb(0.24, 0.28, 0.34);
    let light = Color::rgb(0.36, 0.42, 0.5);
    ground(&mut level, steel, [0.0, 10.0], [22.0, 34.0]);
    for x in [-11.0, 11.0] {
        block(&mut level, light, [x, 10.0], [0.6, 4.0, 34.0]);
    }
    for z in [-7.0, 27.0] {
        block(&mut level, light, [0.0, z], [22.0, 4.0, 0.6]);
    }
    for (at, size) in [
        ([-7.0, 6.0], [7.5, 3.2, 0.6]),
        ([6.5, 12.0], [8.5, 3.2, 0.6]),
        ([-3.0, 17.0], [0.6, 3.2, 9.0]),
        ([4.0, 5.0], [1.6, 1.1, 1.6]),
        ([-1.0, 9.5], [1.6, 1.1, 1.6]),
        ([7.5, 18.0], [1.6, 1.1, 1.6]),
    ] {
        block(&mut level, light, at, size);
    }
    for (x, z) in [(1.2, 8.5), (-5.0, 11.0), (2.0, 20.0), (-7.0, 20.0)] {
        let drone = level.enemy([x, 0.0, z]);
        level.name(drone, "Drone");
    }
    level
}

fn shoot(game: &mut Play, who: ObjectId) {
    let shots = game.number("shots");
    if game.number("loads until") > game.score().seconds {
        return;
    }
    if shots <= 0.0 {
        load(game);
        return;
    }
    game.set_number("shots", shots - 1.0);
    game.set_number("kick", 1.0);
    if let (Some(hit), Some(from)) = (game.aimed_at(REACH), game.feet_of(who)) {
        let way = game.feet_of(hit).unwrap_or(from) - from;
        game.hurt(hit, 1.0, way.normalize_or_zero() * 0.5);
    }
}

fn load(game: &mut Play) {
    let now = game.score().seconds;
    let missing = MAGAZINE as f32 - game.number("shots");
    if missing > 0.0 && game.number("spare") > 0.0 && game.number("loads until") <= now {
        game.set_number("loads until", now + LOADS);
    }
}

fn guard(game: &mut Play) {
    let now = game.score().seconds;
    let kick = game.number("kick") - game.passed().as_secs_f32() * 5.0;
    game.set_number("kick", kick.max(0.0));
    let until = game.number("loads until");
    if until > 0.0 && until <= now {
        game.set_number("loads until", 0.0);
        let (shots, spare) = (game.number("shots"), game.number("spare"));
        let more = (MAGAZINE as f32 - shots).min(spare);
        game.set_number("shots", shots + more);
        game.set_number("spare", spare - more);
    }
    // Nearer, through the scope.
    let mut eyes = PerspectivePreset::first_person();
    if looks_through_scope(game) {
        eyes.fov_degrees = 24.0;
    }
    game.set_perspective(eyes);
}

fn looks_through_scope(game: &Play) -> bool {
    game.is_held(hero(game), "block")
}

fn shooter_hud(game: &Play, hud: &mut Hud) {
    hud.look(HudLook::visor());
    let who = hero(game);
    let now = game.score().seconds;
    let aim = if looks_through_scope(game) {
        Crosshair::scope()
    } else {
        Crosshair::cross().spread(0.1 + game.number("kick") * 0.7)
    };
    hud.aim(aim.on(game.aimed_at(REACH).is_some()));
    hud.put(
        HudSpot::BottomLeft,
        HeroCard::of(game, who).sign(Sign::Shield),
    );
    let spare = game.number("spare") as u32;
    let mut ammo = Ammo::new(game.number("shots") as u32, MAGAZINE)
        .spare(spare)
        .name("Pulse rifle");
    let loads = game.number("loads until") - now;
    if loads > 0.0 {
        ammo = ammo.loads(1.0 - loads / LOADS);
    }
    hud.put(HudSpot::BottomRight, ammo);
    hud.put(HudSpot::Top, Compass::of(game).sign(Sign::Bolt, REACTOR));
    hud.put(
        HudSpot::TopLeft,
        MiniMap::around(game, 11.0).sign(Sign::Bolt, REACTOR),
    );
    hud.put(
        HudSpot::TopRight,
        News::of(game).sign("beaten", Sign::Skull),
    );
    hud.mark(REACTOR, Mark::new(Sign::Bolt).words("Reactor"));
    // Whoever is nearest did it.
    if game.events().contains(&PlayEvent::Hit) {
        let near = game.enemies_near(game.feet(), 6.0);
        if let Some(from) = near.first().and_then(|who| game.feet_of(*who)) {
            hud.danger(from);
        }
    }
    hud.hits();
}

/// Something in the hands of who can't be seen.
fn hold_blaster(game: &Play, scene: &mut Scene3d) {
    if game.level() != SHOOTER {
        return;
    }
    let camera = game.camera();
    // Their own arms don't get in the way.
    let eye = camera.eye();
    scene.cubes.retain(|part| part.position.distance(eye) > 1.2);
    if looks_through_scope(game) {
        return;
    }
    let turn = Quat::from_rotation_y(camera.yaw) * Quat::from_rotation_x(-camera.pitch);
    let back = game.number("kick") * 0.05;
    for (at, size, color) in [
        (
            [0.17, -0.17, -0.42],
            [0.05, 0.075, 0.36],
            [0.16, 0.19, 0.24],
        ),
        ([0.17, -0.12, -0.36], [0.022, 0.03, 0.14], [0.3, 0.85, 1.0]),
        (
            [0.17, -0.165, -0.65],
            [0.028, 0.028, 0.16],
            [0.4, 0.46, 0.54],
        ),
    ] {
        let at = Vec3::from_array(at) + Vec3::Z * back;
        let [r, g, b] = color;
        scene.cubes.push(Cube {
            position: eye + turn * at,
            rotation: turn,
            scale: Vec3::from_array(size),
            color: Color::rgb(r, g, b),
            ..Cube::default()
        });
    }
}

// 2. The adventure.

const TEMPLE: Vec3 = Vec3::new(-14.0, 0.0, 34.0);
const LETTER: Vec3 = Vec3::new(3.5, 0.6, 7.0);
/// Where the way to the temple goes.
const WAY: [Vec3; 5] = [
    Vec3::new(0.0, 0.0, 2.0),
    Vec3::new(0.0, 0.0, 16.0),
    Vec3::new(-8.0, 0.0, 19.0),
    Vec3::new(-14.0, 0.0, 26.0),
    TEMPLE,
];

fn village() -> Level {
    let mut level = Level::new();
    level.sky(SkyKind::Sunset);
    let hero = level.hero();
    level.name(hero, "Mira");
    let grass = Color::rgb(0.36, 0.48, 0.28);
    let path = Color::rgb(0.66, 0.57, 0.42);
    ground(&mut level, grass, [0.0, 16.0], [60.0, 60.0]);
    for (at, size) in [
        ([0.0, 8.0], [3.0, 20.0]),
        ([-6.0, 18.0], [14.0, 3.0]),
        ([-14.0, 26.0], [3.0, 18.0]),
    ] {
        let mut way = Object::cube("Way", path);
        way.scale = Track::new(Vec3::new(size[0], 0.1, size[1]));
        level.add(way, [at[0], -0.02, at[1]]);
    }
    let walls = [
        Color::rgb(0.75, 0.62, 0.48),
        Color::rgb(0.62, 0.45, 0.38),
        Color::rgb(0.55, 0.55, 0.52),
    ];
    for (n, (at, size)) in [
        ([6.0, 3.0], [5.0, 4.0, 5.0]),
        ([-6.0, 4.0], [5.0, 3.4, 7.0]),
        ([7.0, 13.0], [6.0, 5.0, 6.0]),
        ([-7.0, 12.5], [5.0, 3.6, 4.0]),
        ([2.0, 23.0], [8.0, 4.2, 5.0]),
        ([-21.0, 22.0], [5.0, 3.6, 6.0]),
        ([-7.0, 27.0], [5.0, 4.6, 5.0]),
        ([-18.5, 34.0], [1.6, 7.0, 1.6]),
        ([-9.5, 34.0], [1.6, 7.0, 1.6]),
        ([-14.0, 39.0], [11.0, 6.0, 4.0]),
    ]
    .into_iter()
    .enumerate()
    {
        block(&mut level, walls[n % 3], at, size);
    }
    let mut letter = Object::cube("Letter", Color::rgb(0.95, 0.9, 0.75));
    letter.scale = Track::new(Vec3::new(0.5, 0.6, 0.06));
    letter.role = Role::Scenery;
    level.add(letter, LETTER);
    level
}

fn travel(game: &mut Play) {
    let feet = game.feet();
    if game.number("found") == 0.0 && feet.z > 3.0 {
        game.set_number("found", 1.0);
        game.add_news("found", "A rusty key");
        game.set_number("done", 0.4);
    }
    if game.number("there") == 0.0 && feet.distance(TEMPLE) < 4.0 {
        game.set_number("there", 1.0);
        game.banner("The temple\nSomeone was here before");
    }
    // Who walks away stops reading.
    if feet.distance(LETTER) > 4.0 {
        game.set_number("reads", 0.0);
    }
}

fn read(game: &mut Play) {
    let near = game.level() == STORY || game.feet().distance(LETTER) < 3.0;
    let reads = game.number("reads");
    game.set_number("reads", if near { 1.0 - reads } else { 0.0 });
}

fn adventure_hud(game: &Play, hud: &mut Hud) {
    hud.look(HudLook::legend());
    let has_key = game.number("found") > 0.0;
    let map = |far| {
        let map = MiniMap::around(game, far).name("Old Harrow");
        map.route(WAY).sign(Sign::Flag, TEMPLE)
    };
    if game.number("reads") > 0.0 {
        let words = "The door under the temple opens for whoever has the key and isn't \
                     afraid of the dark.\n\nI have only one of the two.";
        hud.put(
            HudSpot::Middle,
            Letter::new("Dear Mira,", words).from("Osk"),
        );
    } else if game.is_held(hero(game), "map") {
        hud.put(HudSpot::Middle, map(26.0).north_up().large());
    }
    hud.put(HudSpot::TopLeft, HeroCard::of(game, hero(game)).power(0.7));
    hud.put(
        HudSpot::TopLeft,
        Rank::new(7, game.number("done")).name("Wanderer"),
    );
    hud.put(HudSpot::TopRight, map(16.0));
    hud.put(
        HudSpot::Right,
        Goals::new("The sunken temple")
            .goal("Find the key", has_key)
            .goal("Get to the temple", game.number("there") > 0.0),
    );
    hud.put(HudSpot::Top, Compass::of(game).sign(Sign::Flag, TEMPLE));
    let mut belt = Bag::new(6)
        .item(BagItem::new("Sword", Sign::Sword))
        .item(BagItem::new("Potion", Sign::Potion).count(game.number("potions") as u32))
        .item(BagItem::new("Torch", Sign::Flame));
    if has_key {
        belt = belt.item(BagItem::new("Rusty key", Sign::Key).color(Color::rgb(0.8, 0.5, 0.9)));
    }
    hud.put(HudSpot::Bottom, belt.chosen(0));
    hud.put(HudSpot::Left, News::of(game).sign("found", Sign::Key));
    if game.number("reads") == 0.0 {
        if game.feet().distance(LETTER) < 3.0 {
            hud.put(HudSpot::BottomRight, KeyTip::new("use", "Read the letter"));
        } else {
            hud.put(HudSpot::BottomRight, KeyTip::new("map", "Map"));
        }
    }
}

// 3. The story.

fn harbour() -> Level {
    let mut level = Level::new();
    level.sky(SkyKind::Night);
    let hero = level.hero();
    level.name(hero, "June");
    ground(
        &mut level,
        Color::rgb(0.3, 0.3, 0.34),
        [0.0, 6.0],
        [30.0, 24.0],
    );
    let brick = Color::rgb(0.42, 0.26, 0.24);
    for (at, size) in [
        ([-9.0, 9.0], [7.0, 7.0, 8.0]),
        ([9.0, 10.0], [7.0, 5.0, 10.0]),
        ([0.0, 16.0], [9.0, 9.0, 3.0]),
        ([4.0, 5.0], [1.4, 1.4, 1.4]),
    ] {
        block(&mut level, brick, at, size);
    }
    level
}

/// When which part of the story comes, in seconds.
const FILM: f32 = 4.0;
const PHONE: f32 = 7.5;

fn story_hud(game: &Play, hud: &mut Hud) {
    hud.look(HudLook::clean());
    let now = game.score().seconds;
    if now < FILM {
        let title = Title::new("The night ferry").above("Chapter one");
        hud.title(title.below("Pier 9, a quarter to twelve"));
        return;
    }
    if now < PHONE {
        hud.cinema();
        return;
    }
    let at = now - PHONE;
    let mut chat = Chat::new("Sam");
    let all = [
        (0.6, false, "are you there yet?"),
        (2.2, true, "At the pier. It's too quiet"),
        (3.8, false, "the ferry left an hour ago"),
        (5.6, true, "Then whose light is that?"),
        (8.0, false, "june. don't go near it"),
    ];
    for (comes, is_mine, words) in all {
        if at >= comes {
            chat = if is_mine {
                chat.mine(words)
            } else {
                chat.theirs(words)
            };
        } else if !is_mine && at >= comes - 1.2 {
            chat = chat.types();
        }
    }
    hud.put(HudSpot::BottomRight, chat);
    hud.put(
        HudSpot::TopLeft,
        Goals::new("Tonight").goal("Follow the light", false),
    );
    if game.number("reads") > 0.0 {
        let words = "Last ferry 22:40.\n\nAfter that, please don't ring the bell. \
                     Something else answers it.";
        hud.put(HudSpot::Middle, Letter::new("To all passengers", words));
    } else {
        hud.put(HudSpot::BottomLeft, KeyTip::new("use", "Read the note"));
    }
    hud.mark(
        Vec3::new(0.0, 2.0, 13.0),
        Mark::new(Sign::Star).words("A light"),
    );
}

// 4. The race.

/// The middle of the track, how far it is around it, and how many laps there are.
const MIDDLE: Vec3 = Vec3::new(0.0, 0.0, 14.0);
const AROUND: Vec2 = Vec2::new(18.0, 13.0);
const LAPS: u32 = 3;
/// How fast the others go, in laps in a second.
const RIVALS: [(&str, f32); 2] = [("Vex", 0.052), ("Koda", 0.046)];

/// Where someone is who has gone so many laps.
fn on_track(laps: f32, aside: f32) -> Vec3 {
    let (sin, cos) = (laps * TAU).sin_cos();
    let far = AROUND + Vec2::splat(aside);
    MIDDLE + Vec3::new(far.x * sin, 0.0, -far.y * cos)
}

fn track() -> Level {
    let mut level = Level::new();
    level.sky(SkyKind::Day);
    let hero = level.hero();
    level.name(hero, "You");
    level.start_at(on_track(0.0, 0.0));
    ground(
        &mut level,
        Color::rgb(0.35, 0.52, 0.33),
        [0.0, 14.0],
        [70.0, 60.0],
    );
    for step in 0..40 {
        let along = step as f32 / 40.0;
        let colors = [Color::rgb(0.9, 0.9, 0.92), Color::rgb(0.85, 0.2, 0.2)];
        for aside in [-3.0, 3.0] {
            let at = on_track(along, aside);
            block(&mut level, colors[step % 2], [at.x, at.z], [1.2, 0.5, 1.2]);
        }
    }
    for (n, (name, _)) in RIVALS.into_iter().enumerate() {
        let colors = [Color::rgb(0.95, 0.6, 0.1), Color::rgb(0.5, 0.3, 0.9)];
        let mut rival = Object::new(Shape::Sphere, name, colors[n]);
        rival.role = Role::Scenery;
        rival.scale = Track::new(Vec3::splat(1.4));
        level.add(rival, on_track(0.0, 1.0 + n as f32) + Vec3::Y * 0.7);
    }
    level
}

fn race(game: &mut Play) {
    let now = game.score().seconds;
    for (n, (name, speed)) in RIVALS.into_iter().enumerate() {
        if let Some(rival) = game.find(name) {
            game.move_to(rival, on_track(now * speed, 1.0 + n as f32) + Vec3::Y * 0.7);
        }
    }
    let to = (game.feet() - MIDDLE) / Vec3::new(AROUND.x, 1.0, AROUND.y);
    let before = game.number("laps");
    let along = to.x.atan2(-to.z) / TAU;
    // The nearest number of laps that ends there.
    let laps = along + (before - along).round();
    let passed = game.passed().as_secs_f32().max(1e-3);
    let speed = game.number("speed");
    let last = Vec3::new(game.number("x"), 0.0, game.number("z"));
    let gone = game.feet().with_y(0.0).distance(last) / passed;
    game.set_number(
        "speed",
        speed + (gone.min(12.0) - speed) * (passed * 8.0).min(1.0),
    );
    game.set_number("x", game.feet().x);
    game.set_number("z", game.feet().z);
    game.set_number("laps", laps);
    if laps >= LAPS as f32 {
        game.win();
    }
}

fn race_hud(game: &Play, hud: &mut Hud) {
    hud.look(HudLook::arcade());
    let now = game.score().seconds;
    let laps = game.number("laps");
    let mut all = vec![("You", laps)];
    all.extend(RIVALS.map(|(name, speed)| (name, now * speed)));
    all.sort_by(|a, b| b.1.total_cmp(&a.1));
    let lap = (laps.max(0.0) as u32 + 1).min(LAPS);
    let mut board = Board::new(format!("Lap {lap} of {LAPS}"));
    let first = all[0].1;
    for (n, (name, laps)) in all.into_iter().enumerate() {
        let behind = (first - laps) * TAU * AROUND.x;
        let told = if n == 0 {
            "first".into()
        } else {
            format!("-{behind:.0} m")
        };
        board = board.line(name, told);
        if name == "You" {
            board = board.chosen(n);
        }
    }
    hud.put(HudSpot::TopLeft, board);
    let mut map = MiniMap::around(game, 24.0).north_up();
    for (n, (name, _)) in RIVALS.into_iter().enumerate() {
        let colors = [Color::rgb(0.95, 0.6, 0.1), Color::rgb(0.6, 0.4, 1.0)];
        if let Some(at) = game.find(name).and_then(|rival| game.place_of(rival)) {
            map = map.colored(Sign::Bolt, at, colors[n]);
        }
    }
    hud.put(HudSpot::TopRight, map);
    let speed = game.number("speed") * 3.6;
    let gear = (speed / 5.0).ceil().clamp(1.0, 5.0);
    let dial = Dial::new(speed, 30.0).unit("km/h").gear(format!("{gear}"));
    hud.put(HudSpot::BottomRight, dial);
    let told = format!("{}:{:04.1}", now as u32 / 60, now % 60.0);
    hud.put(HudSpot::Top, Count::named("Time", told).sign(Sign::Clock));
    hud.put(HudSpot::BottomLeft, KeyTip::new("run", "Faster"));
}

// 5. The farm.

fn farm() -> Level {
    let mut level = Level::new();
    level.sky(SkyKind::Day);
    let hero = level.hero();
    level.name(hero, "Poppy");
    ground(
        &mut level,
        Color::rgb(0.52, 0.7, 0.36),
        [0.0, 8.0],
        [40.0, 36.0],
    );
    block(
        &mut level,
        Color::rgb(0.85, 0.4, 0.35),
        [-7.0, 10.0],
        [6.0, 4.0, 5.0],
    );
    for (n, x) in [2.0, 4.0, 6.0].into_iter().enumerate() {
        let mut row = Object::cube("Row", Color::rgb(0.42, 0.29, 0.2));
        row.scale = Track::new(Vec3::new(1.2, 0.12, 9.0));
        level.add(row, [x, -0.02, 8.0]);
        for step in 0..5 {
            let z = 4.5 + step as f32 * 1.75;
            let (name, color) = [
                ("Carrot", Color::rgb(0.95, 0.5, 0.15)),
                ("Berry", Color::rgb(0.85, 0.2, 0.4)),
            ][(n + step) % 2];
            let mut plant = Object::new(Shape::Sphere, name, color);
            plant.role = Role::Scenery;
            plant.scale = Track::new(Vec3::splat(0.5));
            level.add(plant, [x, 0.3, z]);
        }
    }
    level
}

/// Whoever walks over something ripe has it.
fn pick(game: &mut Play) {
    for name in ["Carrot", "Berry"] {
        for plant in game.find_all(name) {
            let near = |at: Vec3| at.distance(game.feet()) < 0.9;
            if game.place_of(plant).is_some_and(near) {
                game.remove(plant);
                game.set_number(name, game.number(name) + 1.0);
                game.add_news(name, format!("A ripe {}", name.to_lowercase()));
            }
        }
    }
}

fn farm_hud(game: &Play, hud: &mut Hud) {
    hud.look(HudLook::cozy());
    let [carrots, berries] = ["Carrot", "Berry"].map(|name| game.number(name) as u32);
    hud.put(
        HudSpot::TopLeft,
        Clock::new(720.0 - game.score().seconds).name("Spring, day 3"),
    );
    hud.put(
        HudSpot::TopRight,
        Count::new(Sign::Coin, 120 + 5 * (carrots + berries)),
    );
    hud.put(
        HudSpot::TopRight,
        Rank::new(3, (carrots + berries) as f32 / 15.0).name("Green thumb"),
    );
    hud.put(
        HudSpot::Left,
        Goals::new("For the soup")
            .count("Carrots", carrots.min(5), 5)
            .count("Berries", berries.min(5), 5),
    );
    hud.put(
        HudSpot::Right,
        News::of(game)
            .sign("Carrot", Sign::Star)
            .sign("Berry", Sign::Heart),
    );
    hud.put(
        HudSpot::Bottom,
        Bag::new(8)
            .item(BagItem::new("Watering can", Sign::Potion))
            .item(
                BagItem::new("Carrots", Sign::Star)
                    .count(carrots)
                    .color(Color::rgb(1.0, 0.6, 0.2)),
            )
            .item(
                BagItem::new("Berries", Sign::Heart)
                    .count(berries)
                    .color(Color::rgb(1.0, 0.4, 0.6)),
            )
            .chosen(0),
    );
    hud.mark(
        Vec3::new(-7.0, 4.2, 10.0),
        Mark::new(Sign::Flag).words("Home").only_there(),
    );
}

/// Play them without a window: `cargo test -p rndr_game --example five_games`.
#[cfg(test)]
mod tests {
    use super::*;
    use rndr_game::Rehearsal;

    fn shows(game: &mut Rehearsal, words: &str) -> bool {
        game.words().iter().any(|shown| shown.contains(words))
    }

    #[test]
    fn a_shot_hits_who_is_in_the_middle_and_loading_takes_from_the_rest() {
        let mut game = game(1).rehearse();
        game.wait(0.3);
        let drone = game.game().enemies()[0];
        game.change(|game| game.place(drone, Vec3::new(0.0, 0.0, 5.0)));
        let before = game.game().health(drone);
        game.press(0, "punch");
        game.wait(0.1);
        assert!(game.game().health(drone) < before);
        assert_eq!(game.game().number("shots"), 23.0);
        assert!(shows(&mut game, "Pulse rifle"));
        game.press(0, "use");
        game.wait(LOADS + 0.2);
        assert_eq!(game.game().number("shots"), 24.0);
        assert_eq!(game.game().number("spare"), 89.0);
        for _ in 0..3 {
            game.press(0, "punch");
            game.wait(0.1);
        }
        assert!(shows(&mut game, "Drone down"));
    }

    #[test]
    fn a_letter_is_read_only_near_it() {
        let mut game = game(2).rehearse();
        game.wait(0.3);
        game.press(0, "use");
        game.wait(0.3);
        assert!(!shows(&mut game, "Dear Mira"));
        game.change(|game| game.place(hero(game), Vec3::new(1.5, 0.0, 6.5)));
        game.wait(0.2);
        assert!(shows(&mut game, "A rusty key"));
        game.press(0, "use");
        game.wait(0.3);
        assert!(shows(&mut game, "Dear Mira"));
    }

    #[test]
    fn the_story_goes_from_its_title_to_the_phone() {
        let mut game = game(3).rehearse();
        game.wait(1.0);
        assert!(shows(&mut game, "The night ferry"));
        assert!(!shows(&mut game, "Sam"));
        game.wait(FILM);
        assert!(!shows(&mut game, "The night ferry"));
        game.wait(FILM + PHONE);
        assert!(shows(&mut game, "june. don't go near it"));
    }

    #[test]
    fn three_laps_win_the_race() {
        let mut game = game(4).rehearse();
        game.wait(0.2);
        for step in 1..=LAPS * 8 {
            assert_eq!(game.game().score().phase, Phase::Playing);
            let at = on_track(step as f32 / 8.0 + 0.001, 0.0);
            game.change(|game| game.place(hero(game), at));
            game.wait(0.05);
        }
        assert_eq!(game.game().score().phase, Phase::Won);
    }

    #[test]
    fn what_is_picked_is_in_the_bag_and_tab_goes_on() {
        let mut game = game(5).rehearse();
        game.wait(0.2);
        game.change(|game| game.place(hero(game), Vec3::new(2.0, 0.0, 4.5)));
        game.wait(0.2);
        assert_eq!(game.game().number("Carrot"), 1.0);
        assert!(shows(&mut game, "A ripe carrot"));
        game.press(0, "next");
        game.wait(0.3);
        assert_eq!(game.game().level(), SHOOTER);
        assert!(shows(&mut game, "Pulse rifle"));
    }
}
