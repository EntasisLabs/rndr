//! What a game has over its picture, without a window.
#![cfg(all(feature = "editor", not(target_arch = "wasm32")))]

use rndr_core::{Color, KeyCode, Rect};
use rndr_kit::{Button, IntoView};
use rndr_motion::glam::Vec3;
use rndr_motion::{Document, Line, Object, Play, Project, Role, Strength};
use rndr_motion_ui::{
    Ammo, Bag, BagItem, Board, BossBar, Chat, Clock, Combo, Compass, Count, Crosshair, Dial, Goals,
    HeroCard, Hud, HudLook, HudSpot, KeyTip, Letter, Mark, Meter, MiniMap, Moves, News, PadButton,
    Player, PlayerAct, Radar, Rank, Sign, Slot, Title,
};
use rndr_paint::DrawnText;
use rndr_ui::UiTheme;

type Ui = rndr_kit::Harness<Player>;

/// Two heroes, and an enemy a while ahead of them who does nothing.
fn level() -> Document {
    let mut project = Project::default();
    for (name, role, at) in [
        ("Ann", Role::Hero, [1.0, 0.5, 0.0]),
        ("Bo", Role::Hero, [-1.0, 0.5, 0.0]),
        ("Thug", Role::Enemy, [0.0, 0.5, 6.0]),
    ] {
        let mut one = Object::cube(name, Color::WHITE).at(Vec3::from(at));
        one.role = role;
        project.add(one).unwrap();
    }
    project.document().clone()
}

fn strong(game: &mut Play) {
    let strength = Strength {
        health: 10.0,
        speed: 0.0,
        ..Strength::default()
    };
    for who in game.heroes().into_iter().chain(game.enemies()) {
        game.set_strength(who, strength);
    }
}

fn play(hud: impl FnMut(&Play, &mut Hud) + 'static) -> Player {
    Player::new("Hud", &level(), None).on_start(strong).hud(hud)
}

fn start(player: Player) -> Ui {
    start_in(player, (1280.0, 800.0))
}

fn start_in(player: Player, size: (f32, f32)) -> Ui {
    let mut ui = Ui::build(player, size, |_| {});
    Player::install(ui.app());
    ui.frame();
    ui.wait(100);
    ui
}

fn looks_and_sizes() -> impl Iterator<Item = (HudLook, (f32, f32))> {
    let looks = [
        HudLook::arcade(),
        HudLook::clean(),
        HudLook::legend(),
        HudLook::visor(),
        HudLook::cozy(),
    ];
    looks.into_iter().flat_map(|look| {
        let sizes = [(1280.0, 800.0), (820.0, 520.0), (2560.0, 1300.0)];
        sizes.map(|size| (look.clone(), size))
    })
}

fn nothing_is_over_another(texts: &[DrawnText]) {
    for (n, one) in texts.iter().enumerate() {
        for other in &texts[n + 1..] {
            // Its shadow.
            if one.text == other.text {
                continue;
            }
            let (a, b) = (one.bounds, other.bounds);
            let across = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
            let down = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
            assert!(across < 2.0 || down < 2.0, "{one:?} and {other:?}");
        }
    }
}

/// All parts at once, in each look: nothing is left out, and nothing is over another.
#[test]
fn every_part_says_what_it_was_given_in_each_look() {
    for (look, size) in looks_and_sizes() {
        let player = play(|game, hud| {
            let [ann, bo] = game.heroes()[..] else {
                panic!("two play");
            };
            hud.put(HudSpot::TopLeft, HeroCard::of(game, ann).power(0.5));
            hud.put(HudSpot::TopRight, HeroCard::of(game, bo).lives(2));
            let goals = Goals::new("The docks").goal("Find the key", true);
            hud.put(HudSpot::TopLeft, goals.count("Beat them", 3, 8));
            hud.put(HudSpot::Top, Clock::new(41.2).name("Round"));
            hud.put(HudSpot::TopRight, Radar::around(game, 9.0));
            hud.put(HudSpot::Left, Combo::new(12).left(0.5).cheers("Wow"));
            hud.put(HudSpot::Right, Count::new(Sign::Coin, 128));
            hud.put(HudSpot::Right, Meter::new("Heat", 0.7));
            hud.put(HudSpot::Middle, KeyTip::new("kick", "Open it"));
            let boss = BossBar::new("Kuro").title("Of the docks").health(0.5);
            hud.put(HudSpot::Bottom, boss.parts(4));
            let slot = Slot::new(Sign::Boot, "kick").waits(1.2, 3.0);
            hud.put(HudSpot::BottomLeft, Moves::new(0).slot(slot));
            hud.mark(Vec3::Z * 3.0, Mark::new(Sign::Flag).words("Exit"));
        });
        let keys = [KeyCode::Letter('e'), KeyCode::Letter('i')];
        let player = player.action("kick", keys, PadButton::East);
        let mut ui = start_in(player.look(look), size);
        ui.wait(500);
        let texts = rndr_paint::frame(ui.app()).texts();
        let words: Vec<String> = texts.iter().map(|text| text.text.to_lowercase()).collect();
        for given in [
            "Ann",
            "Bo",
            "The docks",
            "Find the key",
            "3/8",
            "Round",
            "42",
            "12",
            "Wow",
            "128",
            "Heat",
            "Open it",
            "Kuro",
            "Of the docks",
            "1.2",
            "E",
        ] {
            let given = given.to_lowercase();
            assert!(words.contains(&given), "{given}: {words:?}");
        }
        assert!(words.iter().any(|w| w.starts_with("exit")), "{words:?}");
        nothing_is_over_another(&texts);
    }
}

/// A key is the one the player has: another one for the second, and one of a gamepad.
#[test]
fn moves_show_the_keys_of_their_player() {
    let slots = |player| {
        Moves::new(player)
            .slot(Slot::new(Sign::Boot, "kick"))
            .slot(Slot::new(Sign::Fist, "punch"))
            .slot(Slot::new(Sign::Bolt, "nothing"))
    };
    let player = play(move |_, hud| {
        hud.put(HudSpot::BottomLeft, slots(0));
        hud.put(HudSpot::BottomRight, slots(1));
    });
    let keys = [KeyCode::Letter('e'), KeyCode::Letter('i')];
    let mut game = player.action("kick", keys, PadButton::East).rehearse();
    game.wait(0.3);
    let words = game.words();
    let shown = |key: &str| words.iter().any(|word| word == key);
    for key in ["E", "F", "I", "K"] {
        assert!(shown(key), "{key}: {words:?}");
    }
}

/// How much was lost flies off who lost it, for a moment.
#[test]
fn hits_fly_off_only_when_asked() {
    for shows in [true, false] {
        let player = play(move |_, hud| {
            if shows {
                hud.hits();
            }
        });
        let mut game = player.rehearse();
        game.wait(0.2);
        game.change(|game| {
            let thug = game.enemies()[0];
            game.hurt(thug, 2.5, Vec3::Z);
        });
        game.wait(0.1);
        assert_eq!(game.words().contains(&"2.5".to_owned()), shows);
        game.wait(1.5);
        assert!(!game.words().contains(&"2.5".to_owned()));
    }
}

/// Without a HUD of its own, a game has the usual one, and so has one that asks for it.
#[test]
fn the_usual_is_there_and_can_be_added_to() {
    let boss = |game: &mut Play| {
        let thug = game.enemies()[0];
        game.show_health(thug, "Kuro");
        game.show("Wave", 3);
    };
    let without = Player::new("Hud", &level(), None).on_start(strong);
    let with = play(|game, hud| {
        hud.usual(game).put(HudSpot::Right, Count::named("Fish", 7));
    });
    for (player, more) in [(without, false), (with, true)] {
        let mut game = player.on_start(boss).rehearse();
        game.wait(0.3);
        let words = game.words();
        for given in ["Ann", "Bo", "Kuro", "Wave", "3", "Lives"] {
            assert!(words.iter().any(|w| w == given), "{given}: {words:?}");
        }
        assert_eq!(words.iter().any(|w| w == "Fish"), more);
    }
}

/// Views of the UI kit go in the same places, below what is painted there, and their
/// buttons do what a key does.
#[test]
fn a_button_of_the_kit_is_an_action() {
    let player = play(|game, hud| {
        let bombs = game.number("bombs");
        hud.put(HudSpot::TopLeft, HeroCard::of(game, game.heroes()[0]));
        let button = Button::new(format!("Bombs: {bombs}"));
        let button = button.on_press(PlayerAct::Press("bomb".into()));
        hud.put(HudSpot::TopLeft, button.into_view());
    });
    let player = player
        .action("bomb", [KeyCode::Letter('b')], None)
        .on_press("bomb", |game, who| {
            assert_eq!(who, game.heroes()[0]);
            game.set_number("bombs", game.number("bombs") + 1.0);
        });
    let mut ui = start(player);
    let path = "hud/own/at/0/each/0/view";
    let place = |ui: &mut Ui| {
        let world = ui.app().world();
        let button = rndr_kit::entity::<Player>(world, path).unwrap();
        *world.get::<Rect>(button).unwrap()
    };
    let at = place(&mut ui);
    assert!(at.x < 40.0 && at.y > 100.0 && at.y < 250.0, "{at:?}");
    ui.run(&format!("expect {path} Bombs: 0")).unwrap();
    // As a hand does it, over the picture.
    let middle = [at.x + at.w / 2.0, at.y + at.h / 2.0];
    ui.drag_on("viewport", &[middle, middle, middle]).unwrap();
    ui.wait(100);
    ui.run(&format!("expect {path} Bombs: 1")).unwrap();
    ui.key("b").unwrap();
    ui.wait(100);
    ui.run(&format!("expect {path} Bombs: 2")).unwrap();
}

/// While people talk there is only that, and then all of it is back.
#[test]
fn it_makes_room_for_who_talks() {
    let player = play(|_, hud| {
        hud.put(HudSpot::Right, Count::named("Fish", 7));
        hud.mark(Vec3::Z * 3.0, Mark::new(Sign::Flag).words("Exit"));
    });
    let mut game = player.rehearse();
    game.wait(0.5);
    let has = |words: Vec<String>, given: &str| words.iter().any(|w| w.starts_with(given));
    assert!(has(game.words(), "Fish") && has(game.words(), "Exit"));
    game.change(|game| {
        let ann = game.heroes()[0];
        game.talk([Line::new(ann, "Look, a boat!")]);
    });
    game.wait(0.5);
    let words = game.words();
    assert!(has(words.clone(), "Look, a boat!"));
    assert!(!has(words.clone(), "Fish") && !has(words, "Exit"));
    game.change(Play::stop_talking);
    game.wait(0.5);
    assert!(has(game.words(), "Fish") && has(game.words(), "Exit"));
}

/// What isn't in the picture has its arrow on the side where it is.
#[test]
fn a_mark_behind_has_an_arrow_and_one_for_near_has_none() {
    let player = play(|_, hud| {
        let behind = Vec3::new(0.0, 0.5, -40.0);
        hud.mark(behind, Mark::new(Sign::Key).words("Key"));
        hud.mark(behind, Mark::new(Sign::Aid).words("Aid").only_there());
    });
    let mut ui = start(player);
    let texts = rndr_paint::frame(ui.app()).texts();
    let key = texts.iter().find(|text| text.text.starts_with("Key"));
    let Rect { x, y, .. } = key.expect("it says where the key is").bounds;
    assert!((500.0..780.0).contains(&x) && y > 500.0, "{x} {y}");
    assert!(!texts.iter().any(|text| text.text.starts_with("Aid")));
}

/// Words that are said in every step are there as well as those said once.
#[test]
fn words_that_go_on_stay() {
    let width = |always: bool| {
        let player = play(|_, _| {}).each_step(move |game| {
            if always || game.score().seconds < 0.02 {
                game.say("The door is open");
                game.banner("Go");
            }
        });
        let mut ui = start(player);
        ui.wait(500);
        let texts = rndr_paint::frame(ui.app()).texts();
        let find = |words: &str| {
            let one = texts
                .iter()
                .find(|text| text.text.eq_ignore_ascii_case(words));
            let one = one.unwrap_or_else(|| panic!("{words}: {texts:?}"));
            (one.bounds.w, one.opacity)
        };
        [find("The door is open"), find("Go")]
    };
    for ((a, seen), (b, other)) in width(true).into_iter().zip(width(false)) {
        assert!((a - b).abs() < b * 0.03, "{a} {b}");
        assert!((seen - other).abs() < 0.05, "{seen} {other}");
    }
}

/// The same for what an adventure, a shooter and a race have.
#[test]
fn every_other_part_says_what_it_was_given_too() {
    for (look, size) in looks_and_sizes() {
        let player = play(|game, hud| {
            let race = Board::new("Lap 2").line("Nix", "0:58").line("Teo", "+1.4");
            hud.put(HudSpot::TopLeft, race.chosen(1));
            let map = MiniMap::around(game, 9.0).name("Docks");
            hud.put(HudSpot::TopRight, map.sign(Sign::Flag, Vec3::X * 90.0));
            hud.put(
                HudSpot::Top,
                Compass::of(game).sign(Sign::Flag, Vec3::Z * 41.0),
            );
            hud.put(HudSpot::Left, Rank::new(7, 0.4).name("Rookie"));
            hud.put(HudSpot::Left, News::of(game).sign("found", Sign::Key));
            hud.put(HudSpot::Right, Ammo::new(24, 30).spare(90).name("Rifle"));
            let speed = Dial::new(132.0, 220.0).unit("km/h").gear("4");
            hud.put(HudSpot::BottomLeft, speed);
            let potion = BagItem::new("Potion", Sign::Potion).count(3);
            hud.put(
                HudSpot::Bottom,
                Bag::new(4).name("Bag").item(potion).chosen(0),
            );
            let letter = Letter::new("Dear Teo", "Come home").from("Mum");
            hud.put(HudSpot::Middle, letter);
        });
        let player = player.on_start(|game| game.add_news("found", "A rusty key"));
        let mut ui = start_in(player.look(look), size);
        ui.wait(700);
        let texts = rndr_paint::frame(ui.app()).texts();
        let words: Vec<String> = texts.iter().map(|text| text.text.to_lowercase()).collect();
        for given in [
            "Lap 2",
            "Nix",
            "0:58",
            "Teo",
            "+1.4",
            "Docks",
            "N",
            "Rookie",
            "7",
            "A rusty key",
            "24",
            "90",
            "Rifle",
            "132",
            "km/h",
            "4",
            "Bag",
            "3",
            "Potion",
            "Dear Teo",
            "Come home",
            "Mum",
        ] {
            let given = given.to_lowercase();
            assert!(words.contains(&given), "{given}: {words:?}");
        }
        assert!(
            words.iter().any(|w| w == "41 m" || w == "40 m"),
            "{words:?}"
        );
        nothing_is_over_another(&texts);
    }
}

/// News go away by themselves, and only the last ones show.
#[test]
fn news_come_and_go() {
    let player = play(|game, hud| {
        hud.put(HudSpot::TopRight, News::of(game));
    });
    let mut game = player.rehearse();
    game.wait(0.2);
    game.change(|game| (0..9).for_each(|n| game.add_news("found", format!("Fish {n}"))));
    game.wait(0.4);
    let fish = |words: Vec<String>| words.iter().filter(|w| w.starts_with("Fish")).count();
    assert_eq!(fish(game.words()), 5);
    assert!(game.words().contains(&"Fish 8".to_owned()));
    game.wait(6.0);
    assert_eq!(fish(game.words()), 0);
}

/// Over a title and in a film there is nothing else, and all of it is back after that.
#[test]
fn a_title_and_a_film_have_the_screen_for_themselves() {
    let player = play(|game, hud| {
        hud.put(HudSpot::Right, Count::named("Fish", 7));
        match game.number("scene") as u32 {
            1 => {
                hud.title(Title::new("The docks").above("Chapter one").below("Rain"));
            }
            2 => {
                hud.cinema();
            }
            _ => {}
        }
    });
    let mut game = player.rehearse();
    game.wait(0.5);
    let has = |words: &[String], given: &str| words.iter().any(|w| w == given);
    assert!(has(&game.words(), "Fish"));
    game.change(|game| game.set_number("scene", 1.0));
    game.wait(1.5);
    let words = game.words();
    for given in ["The docks", "Chapter one", "Rain"] {
        assert!(has(&words, given), "{given}: {words:?}");
    }
    assert!(!has(&words, "Fish"));
    game.change(|game| game.set_number("scene", 2.0));
    game.wait(1.0);
    assert!(!has(&game.words(), "The docks") && !has(&game.words(), "Fish"));
    game.change(|game| game.set_number("scene", 0.0));
    game.wait(0.5);
    assert!(has(&game.words(), "Fish"));
}

/// Of a long chat the end is there, and long messages go on in the next line.
#[test]
fn a_chat_shows_its_end() {
    let player = play(|_, hud| {
        let mut chat = Chat::new("Nix");
        for n in 0..20 {
            chat = chat.theirs(format!("Message {n}")).mine("Yes");
        }
        let long = "This one is so long that it takes more than one line on a phone";
        hud.put(HudSpot::BottomRight, chat.theirs(long));
    });
    let mut ui = start(player);
    ui.wait(700);
    let texts = rndr_paint::frame(ui.app()).texts();
    let find = |words: &str| texts.iter().find(|text| text.text.starts_with(words));
    let long = find("This one").expect("the last message").bounds;
    assert!(long.w < 220.0 && long.h > 50.0, "{long:?}");
    assert!(find("Message 19").is_some() && find("Message 3").is_none());
}

/// A game can look otherwise from one moment to the next, with its buttons.
#[test]
fn the_look_changes_while_it_is_played() {
    let player = play(|game, hud| {
        let is_space = game.number("space") > 0.0;
        hud.look(if is_space {
            HudLook::visor()
        } else {
            HudLook::cozy()
        });
        hud.aim(Crosshair::cross());
        hud.put(HudSpot::Right, Count::named("Fish", 7));
    });
    let mut game = player.rehearse();
    game.wait(0.3);
    let font = |game: &mut rndr_motion_ui::Rehearsal| {
        let world = game.keyboard().app().world();
        world.resource::<UiTheme>().unwrap().ui_family.clone()
    };
    let before = font(&mut game);
    game.change(|game| game.set_number("space", 1.0));
    game.wait(0.3);
    assert_ne!(font(&mut game), before);
}
