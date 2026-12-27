use super::super::tests::{character, go, head, play, stage, STILL};
use super::*;
use crate::Project;

const FRAME: f32 = 1.0 / 60.0;
const PUNCH: Controls = Controls {
    punch: true,
    ..STILL
};

/// Add a cube one unit high that is an enemy, with its feet at `at`.
fn enemy(project: &mut Project, at: Vec3) -> ObjectId {
    let mut object = Object::cube("Enemy", Color::WHITE).at(at + Vec3::Y * 0.5);
    object.role = Role::Enemy;
    project.add(object).unwrap()
}

/// Ann at the start, who can punch when her animation is called that, and others
/// like her who are enemies.
fn people(clip: &str, at: &[Vec3]) -> Project {
    let mut project = character(clip);
    let model = Arc::clone(&project.document().characters[0].model);
    for at in at {
        project.add_model(Arc::clone(&model), "Bob", *at).unwrap();
        let first = project.document().characters.last().unwrap().bones[0];
        project.edit(Edit::SetRole(first, Role::Enemy)).unwrap();
    }
    project
}

fn feet(play: &Play, at: usize) -> Vec3 {
    play.enemies.all[at].figure.feet
}

fn mood(play: &Play, at: usize) -> Mood {
    play.enemies.all[at].mood
}

/// Let frames go by until something happened. How many seconds that took.
fn until(play: &mut Play, event: PlayEvent, most: f32) -> f32 {
    for frame in 0..(most / FRAME) as u32 {
        play.step(Duration::from_secs_f32(FRAME), STILL);
        if play.events().contains(&event) {
            return frame as f32 * FRAME;
        }
    }
    panic!("no {event:?} in {most} seconds");
}

fn count(play: &mut Play, seconds: f32, controls: Controls) -> HashMap<PlayEvent, u32> {
    let mut all = HashMap::new();
    for frame in 0..(seconds / FRAME) as u32 {
        let punch = controls.punch && frame.is_multiple_of(30);
        let controls = Controls { punch, ..controls };
        play.step(Duration::from_secs_f32(FRAME), controls);
        for event in play.events() {
            *all.entry(*event).or_default() += 1;
        }
    }
    all
}

fn wall(project: &mut Project, at: Vec3, size: Vec3) -> ObjectId {
    let mut object = Object::cube("Wall", Color::WHITE).at(at);
    object.scale = Track::new(size);
    project.add(object).unwrap()
}

#[test]
fn it_notices_who_is_near_once_and_comes() {
    let mut project = stage(&[]);
    enemy(&mut project, Vec3::Z * 4.0);
    let before = project.document().clone();
    let mut play = play(&project);
    assert_eq!(play.score().lives, Some(3));
    assert_eq!((play.score().all_enemies, play.score().is_game), (1, true));
    let happened = count(&mut play, 1.6, STILL);
    assert_eq!(happened.get(&PlayEvent::Noticed), Some(&1));
    assert!(feet(&play, 0).z < 2.5, "{}", feet(&play, 0));
    assert!(*project.document() == before, "the project stays as it is");

    // Who is far away is left alone, and it stays about where it is.
    let mut project = stage(&[]);
    enemy(&mut project, Vec3::Z * 14.0);
    let mut play = self::play(&project);
    let mut moved = false;
    for _ in 0..20 {
        assert!(count(&mut play, 1.0, STILL).is_empty());
        let off = feet(&play, 0).distance(Vec3::Z * 14.0);
        assert!(off < ROAMS + 0.1, "{off}");
        moved |= off > 0.2;
    }
    assert!(moved);
}

#[test]
fn it_doesnt_see_through_a_wall() {
    let mut project = stage(&[]);
    enemy(&mut project, Vec3::Z * 4.0);
    let wall = wall(
        &mut project,
        Vec3::new(0.0, 2.0, 2.0),
        Vec3::new(20.0, 4.0, 0.2),
    );
    assert!(count(&mut play(&project), 3.0, STILL).is_empty());
    project.edit(Edit::Remove(wall)).unwrap();
    assert!(!count(&mut play(&project), 3.0, STILL).is_empty());
}

#[test]
fn it_goes_around_a_wall_to_who_it_has_seen() {
    let mut project = stage(&[]);
    enemy(&mut project, Vec3::Z * 5.0);
    // It can be seen over, but not walked over.
    let size = Vec3::new(5.0, 0.7, 0.3);
    wall(&mut project, Vec3::new(1.5, 0.35, 2.5), size);
    let mut play = play(&project);
    let mut side = 0.0f32;
    let mut hit = false;
    for _ in 0..(8.0 / FRAME) as u32 {
        play.step(Duration::from_secs_f32(FRAME), STILL);
        let feet = feet(&play, 0);
        side = side.min(feet.x);
        let inside = (feet.x - 1.5).abs() < 2.5 && (feet.z - 2.5).abs() < 0.15;
        assert!(!inside, "{feet}");
        hit |= play.events().contains(&PlayEvent::Hurt);
    }
    assert!(side < -1.2, "it went past the nearer end: {side}");
    assert!(hit);
}

/// The way out of a room that is open on the far side.
#[test]
fn it_finds_the_way_out_of_a_dead_end() {
    let mut project = stage(&[
        (Vec3::new(0.0, 0.35, 2.0), Vec3::new(4.0, 0.7, 0.3)),
        (Vec3::new(-2.0, 0.35, 4.0), Vec3::new(0.3, 0.7, 4.0)),
        (Vec3::new(2.0, 0.35, 4.0), Vec3::new(0.3, 0.7, 4.0)),
    ]);
    enemy(&mut project, Vec3::Z * 3.5);
    let mut play = play(&project);
    until(&mut play, PlayEvent::Hurt, 15.0);
}

#[test]
fn it_stays_on_its_ledge() {
    let ledge = (Vec3::new(0.0, 1.0, 5.0), Vec3::new(6.0, 2.0, 4.0));
    let mut project = stage(&[ledge]);
    enemy(&mut project, Vec3::new(0.0, 2.0, 5.0));
    let mut play = play(&project);
    let happened = count(&mut play, 8.0, STILL);
    assert!(happened.contains_key(&PlayEvent::Noticed));
    assert!(!happened.contains_key(&PlayEvent::Hurt));
    let at = feet(&play, 0);
    assert!((at.y - 2.0).abs() < 0.01 && at.z > 3.0, "{at}");
    // It came as near as it could.
    assert!(at.z < 3.6, "{at}");
}

#[test]
fn it_walks_up_stairs_and_a_slope() {
    let mut project = stage(&[]);
    enemy(&mut project, Vec3::Z * 9.0);
    for step in 0..5 {
        let high = 0.1 * (step + 1) as f32;
        let at = Vec3::new(0.0, high * 0.5, 7.0 - step as f32 * 0.5);
        wall(&mut project, at, Vec3::new(3.0, high, 0.5));
    }
    let hero = project.document().objects()[0].id();
    wall(
        &mut project,
        Vec3::new(0.0, 0.25, 2.5),
        Vec3::new(3.0, 0.5, 5.0),
    );
    let property = Property::Position;
    let value = Vec3::new(0.0, 1.0, 3.5);
    let up = Edit::Set {
        id: hero,
        property,
        frame: 0,
        value,
    };
    project.edit(up).unwrap();
    let mut play = play(&project);
    until(&mut play, PlayEvent::Hurt, 8.0);
    assert!((feet(&play, 0).y - 0.5).abs() < 0.01);
}

#[test]
fn it_gives_up_and_goes_back() {
    let mut project = stage(&[]);
    enemy(&mut project, Vec3::Z * 4.0);
    let mut play = play(&project);
    until(&mut play, PlayEvent::Noticed, 1.0);
    // It is slower than who runs.
    head(&mut play, Vec3::new(-90.0, 0.0, 0.0), 13.0, true);
    assert!(play.feet().distance(feet(&play, 0)) > 8.0);
    count(&mut play, 25.0, STILL);
    assert!(matches!(mood(&play, 0), Mood::Calm(_)));
    let off = feet(&play, 0).distance(Vec3::Z * 4.0);
    assert!(off < ROAMS + 0.2, "{off}");
}

/// Out of sight it looks for the player where that was last, and then no longer.
#[test]
fn who_hides_is_forgotten() {
    let mut project = stage(&[]);
    enemy(&mut project, Vec3::Z * 3.0);
    let mut play = play(&project);
    until(&mut play, PlayEvent::Noticed, 1.0);
    let mut other = stage(&[(Vec3::new(0.0, 2.0, 0.0), Vec3::new(9.0, 4.0, 0.2))]);
    enemy(&mut other, Vec3::Z * 3.0);
    let walls = self::play(&other).shapes().0;
    let enemy = &mut play.enemies.all[0];
    enemy.mood = Mood::Chases;
    let target = Target {
        feet: Vec3::Z * -1.0,
        tall: 1.0,
        wide: 0.5,
        paces: [WALK, RUN],
        is_well: true,
        is_up: true,
        plays: true,
    };
    let mut passed = 0.0;
    while enemy.mood == Mood::Chases && passed < 9.0 {
        enemy.step(0.0, &[target], &walls, true, true);
        passed += STEP;
    }
    assert!((passed - FORGETS).abs() < 0.05, "{passed}");
}

#[test]
fn a_hit_costs_one_life_and_nobody_hits_who_is_down_or_safe() {
    let mut project = stage(&[]);
    for x in [-1.0, 0.0, 1.0] {
        enemy(&mut project, Vec3::new(x * 1.5, 0.0, 2.5));
    }
    let mut play = play(&project);
    let first = until(&mut play, PlayEvent::Hurt, 4.0);
    assert!(first > HIT.starts + STARTLED);
    assert_eq!(play.score().lives, Some(2));
    assert!(play.is_limp());
    let happened = count(&mut play, 3.9, STILL);
    assert!(!happened.contains_key(&PlayEvent::Hurt), "{happened:?}");
    assert_eq!(play.score().lives, Some(2));
    until(&mut play, PlayEvent::Hurt, 4.0);
    until(&mut play, PlayEvent::Lost, 12.0);
    // They leave it at that.
    count(&mut play, 1.0, STILL);
    assert!((0..3).all(|at| matches!(mood(&play, at), Mood::Calm(_))));
}

/// It can be seen coming, and a few steps are enough to get away.
#[test]
fn who_steps_back_in_time_isnt_hit() {
    let mut project = stage(&[]);
    enemy(&mut project, Vec3::Z * 3.0);
    let mut play = play(&project);
    let mut dodged = 0;
    let mut was = false;
    for _ in 0..(12.0 / FRAME) as u32 {
        let draws = matches!(mood(&play, 0), Mood::Hits(passed) if passed < HIT.starts);
        if draws {
            let away = play.feet() * 2.0 - feet(&play, 0);
            head(&mut play, away, FRAME * 1.5, false);
        } else {
            play.step(Duration::from_secs_f32(FRAME), STILL);
        }
        dodged += u32::from(was && !draws);
        was = draws;
        assert!(!play.events().contains(&PlayEvent::Hurt));
    }
    assert!(dodged >= 3, "{dodged}");
}

#[test]
fn touching_one_doesnt_hurt_and_nobody_stands_in_anybody() {
    let mut project = stage(&[]);
    for at in 0..6 {
        let turn = Quat::from_rotation_y(at as f32);
        enemy(&mut project, turn * Vec3::Z * 3.5);
    }
    let mut play = play(&project);
    let events = count(&mut play, 1.3, STILL);
    assert!(!events.contains_key(&PlayEvent::Hurt));
    let mut up = 0;
    for _ in 0..400 {
        play.step(Duration::from_secs_f32(FRAME), STILL);
        // It gets up where some of them may be.
        up = if play.is_limp() { 0 } else { up + 1 };
        if up < 20 {
            continue;
        }
        for one in 0..6 {
            let at = feet(&play, one);
            assert!(at.distance(play.feet()) > 0.93, "{at}");
            for other in 0..one {
                let far = at.distance(feet(&play, other));
                assert!(far > 0.9, "{far}");
            }
        }
    }
    // Running into one that has its back turned does nothing.
    let mut project = stage(&[]);
    enemy(&mut project, Vec3::NEG_Z * 1.2);
    let mut play = self::play(&project);
    play.enemies.all[0].mood = Mood::Reels(-9.0);
    head(&mut play, Vec3::NEG_Z * 1.4, 1.0, true);
    assert_eq!(play.score().lives, Some(3));
    let far = play.feet().distance(feet(&play, 0));
    assert!((0.95..1.1).contains(&far), "{far}");
}

#[test]
fn two_punches_beat_it_and_that_wins() {
    let mut project = stage(&[]);
    enemy(&mut project, Vec3::Z * 1.4);
    let mut play = play(&project);
    let from = feet(&play, 0);
    let mut all = Vec::new();
    for frame in 0..90 {
        let controls = if frame == 0 { PUNCH } else { STILL };
        play.step(Duration::from_secs_f32(FRAME), controls);
        all.extend(play.happened().iter().map(|it| (it.event, it.at)));
        if frame == 30 {
            let shoved = feet(&play, 0).z - from.z;
            assert!(shoved > 0.4, "{shoved}");
        }
    }
    let struck = all.iter().find(|(e, _)| *e == PlayEvent::Struck).unwrap();
    assert!(struck.1.distance(from) < 1.5 && struck.1.y > 0.3);
    let names: Vec<PlayEvent> = all.iter().map(|(e, _)| *e).collect();
    assert_eq!(
        names.iter().filter(|e| **e == PlayEvent::Noticed).count(),
        1
    );
    assert_eq!(play.score().beaten, 0);
    // It comes back for more.
    while play.enemies.all[0].gap(&target(&play)) > 0.35 {
        go(&mut play, FRAME, STILL);
    }
    let mut beaten = 0;
    for frame in 0..60 {
        let controls = if frame == 0 { PUNCH } else { STILL };
        play.step(Duration::from_secs_f32(FRAME), controls);
        let events = play.events().iter();
        beaten += events.filter(|e| **e == PlayEvent::Beaten).count();
    }
    assert_eq!((beaten, play.score().beaten), (1, 1));
    assert_eq!(play.score().phase, Phase::Playing);
    until(&mut play, PlayEvent::Won, 1.0);

    // It lies there for a while, and then it is gone.
    let id = project.document().objects()[1].id();
    assert!(play.stage.object(id).is_some() && play.bodies.is_some());
    go(&mut play, LIES + FADES, STILL);
    assert!(play.stage.object(id).is_none() && play.bodies.is_none());

    play.start_over();
    assert_eq!((play.score().beaten, play.score().all_enemies), (0, 1));
    assert_eq!((feet(&play, 0), play.score().phase), (from, Phase::Playing));
    assert!(play.stage.object(id).is_some());
}

fn target(play: &Play) -> Target {
    Target {
        feet: play.heroes[0].feet,
        tall: play.heroes[0].tall,
        wide: play.heroes[0].wide,
        paces: play.paces(0),
        is_well: true,
        is_up: true,
        plays: true,
    }
}

#[test]
fn with_a_goal_or_coins_beating_them_isnt_the_end() {
    for role in [Role::Goal, Role::Coin] {
        let mut project = stage(&[]);
        enemy(&mut project, Vec3::Z * 1.6);
        let mut other = Object::cube("Other", Color::WHITE).at(Vec3::X * 20.0);
        other.role = role;
        project.add(other).unwrap();
        let mut play = play(&project);
        play.strike(0, Vec3::Z, 1.0, 1.0);
        play.strike(0, Vec3::Z, 1.0, 1.0);
        assert_eq!(play.score().beaten, 1);
        go(&mut play, 3.0, STILL);
        assert_eq!(play.score().phase, Phase::Playing);
    }
}

#[test]
fn two_people_fall_limp_at_once_and_the_player_too() {
    let at = [Vec3::new(1.0, 0.0, 3.0), Vec3::new(-1.0, 0.0, 3.0)];
    let mut play = play(&people("Punch__1", &at));
    go(&mut play, 0.5, STILL);
    for at in 0..2 {
        play.strike(at, Vec3::Z, 1.0, 1.0);
        play.strike(at, Vec3::Z, 1.0, 1.0);
    }
    play.collapse();
    let from = [feet(&play, 0), feet(&play, 1)];
    go(&mut play, 2.5, STILL);
    let bodies = play.bodies.as_ref().unwrap();
    assert!((0..3).all(|who| bodies.is_limp(who)));
    let tall = play.heroes[0].tall;
    let places = play.stage.places(play.frame);
    for (at, from) in from.into_iter().enumerate() {
        let enemy = &play.enemies.all[at];
        assert!(enemy.figure.feet.z > from.z + 0.5, "it flew");
        // All of it lies on the floor, in one piece.
        let own = &play.stage.characters[at + 1].bones;
        let joints = own.iter().map(|id| places[id].at);
        for joint in joints {
            assert!((-0.02..tall * 0.45).contains(&joint.y), "{joint}");
            assert!(joint.distance(enemy.figure.feet) < tall * 1.1);
        }
    }
    play.recover();
    assert!(!play.is_limp());
    go(&mut play, 4.0, STILL);
    assert!(play.bodies.is_none() && play.stage.characters.len() == 1);
}

#[test]
fn a_punch_reaches_out_and_so_does_the_enemy() {
    let reach = |play: &Play, at: usize| {
        let character = &play.stage.characters[at];
        let places = play.stage.places(play.frame);
        let ends = character.bones.iter().map(|id| places[id].at.z);
        let ends: Vec<f32> = ends.collect();
        [
            ends.iter().copied().fold(f32::INFINITY, f32::min),
            ends.iter().copied().fold(f32::NEG_INFINITY, f32::max),
        ]
    };
    for clip in ["Punch__1", "Nothing_"] {
        let mut play = play(&people(clip, &[Vec3::Z * 6.0]));
        assert_eq!(
            play.heroes[0].cast.as_ref().unwrap().can_strike(),
            clip != "Nothing_"
        );
        play.step(Duration::from_secs_f32(0.1), PUNCH);
        assert_eq!(play.events(), [PlayEvent::Punched, PlayEvent::Noticed]);
        let swings = play.heroes[0].fists.swing().unwrap();
        assert!((1.5..2.5).contains(&swings.1), "{swings:?}");
        go(&mut play, OVER_BY_THEN, STILL);
        let [low, high] = reach(&play, 0);
        assert!(low > -1.5 && high < 1.5, "{low} {high}");
    }
}

const OVER_BY_THEN: f32 = 0.8;

#[test]
fn a_punch_shoves_loose_crates() {
    let mut project = stage(&[]);
    let mut thing = Object::cube("Crate", Color::WHITE).at(Vec3::new(0.0, 0.25, 0.95));
    thing.scale = Track::new(Vec3::splat(0.5));
    thing.role = Role::Loose;
    let id = project.add(thing).unwrap();
    let mut play = play(&project);
    go(&mut play, 1.0, STILL);
    let at = |play: &Play| play.stage.placed(id, play.frame).unwrap().cube.position;
    assert!(at(&play).distance(Vec3::new(0.0, 0.25, 0.95)) < 0.02);
    let happened = count(&mut play, 0.4, PUNCH);
    assert_eq!(happened.get(&PlayEvent::Punched), Some(&1));
    go(&mut play, 1.0, STILL);
    assert!(at(&play).z > 2.0, "{}", at(&play));
}

/// The timeline has it go to and fro until it sees someone, and again after that.
#[test]
fn the_timeline_is_its_patrol() {
    let mut project = stage(&[]);
    let id = enemy(&mut project, Vec3::new(-3.0, 0.0, 12.0));
    let property = Property::Position;
    let last = project.document().last_frame;
    project.edit(Edit::AddKey(id, property, 0)).unwrap();
    for (frame, x) in [(last / 2, 3.0), (last, -3.0)] {
        let value = Vec3::new(x, 0.5, 12.0);
        let set = Edit::Set {
            id,
            property,
            frame,
            value,
        };
        project.edit(set).unwrap();
    }
    let mut play = play(&project);
    let on_time = |play: &Play| {
        let shown = play.scene().cubes[1].position;
        let want = project.document().placed(id, play.shown()).unwrap();
        shown.distance(want.cube.position) < 0.02
    };
    for _ in 0..80 {
        go(&mut play, 0.05, STILL);
        assert!(on_time(&play));
    }
    head(&mut play, Vec3::Z * 8.0, 4.0, true);
    assert!(!on_time(&play) && !matches!(mood(&play, 0), Mood::Calm(_)));
    head(&mut play, Vec3::Z * -90.0, 15.0, true);
    go(&mut play, 25.0, STILL);
    assert!(on_time(&play));
}

#[test]
fn how_often_it_is_drawn_makes_no_difference_to_a_fight() {
    let fight = |rate: u32| {
        let mut project = stage(&[(Vec3::new(0.0, 0.35, 2.0), Vec3::new(3.0, 0.7, 0.3))]);
        enemy(&mut project, Vec3::Z * 4.0);
        enemy(&mut project, Vec3::new(2.0, 0.0, 4.0));
        let mut play = play(&project);
        for _ in 0..rate * 4 {
            play.step(Duration::from_secs(1) / rate, STILL);
        }
        (feet(&play, 0), feet(&play, 1), play.score().lives)
    };
    let (slow, fast) = (fight(30), fight(120));
    assert!(slow.0.distance(fast.0) < 0.05, "{slow:?} {fast:?}");
    assert!(slow.1.distance(fast.1) < 0.05, "{slow:?} {fast:?}");
    assert_eq!(slow.2, fast.2);
}

/// A danger that it holds hurts, a coin stays when it goes, and nobody plays as it.
#[test]
fn what_it_carries_is_what_it_is() {
    let mut project = stage(&[]);
    let id = enemy(&mut project, Vec3::Z * 9.0);
    let mut coin = Object::cube("Coin", Color::WHITE).at(Vec3::new(0.0, 1.4, 9.0));
    coin.role = Role::Coin;
    let coin = project.add(coin).unwrap();
    let to = Some(id);
    let attach = Edit::Attach {
        id: coin,
        to,
        frame: 0,
    };
    project.edit(attach).unwrap();
    let mut play = Play::new(project.document(), Some(id), 0.0).unwrap();
    assert!(play.player() != id);
    play.strike(0, Vec3::Z, 1.0, 1.0);
    play.strike(0, Vec3::Z, 1.0, 1.0);
    go(&mut play, LIES + FADES + 0.1, STILL);
    assert!(play.stage.object(id).is_none());
    let lies = play.stage.placed(coin, 0.0).unwrap().cube.position;
    assert!(lies.z > 9.5 && lies.y < 1.5, "{lies}");
}
