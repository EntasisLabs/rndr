use super::*;
use crate::{person, Project};

const STILL: Controls = Controls {
    go: Vec2::ZERO,
    run: false,
    jump: false,
    punch: false,
    block: false,
};

/// A hero one unit high at the start, and things that are half as wide.
fn level(things: &[(Role, Vec3)]) -> (Project, Vec<ObjectId>) {
    let mut project = Project::default();
    project.add(Object::cube("Hero", Color::WHITE)).unwrap();
    let ids = things.iter().map(|(role, at)| {
        let mut thing = Object::cube(role.name(), Color::WHITE).at(*at);
        thing.role = *role;
        thing.scale = Track::new(Vec3::splat(0.5));
        project.add(thing).unwrap()
    });
    let ids = ids.collect();
    (project, ids)
}

/// Someone at the start in place of the hero, and Bob at `bob`. Their bones.
fn people(project: &mut Project, bob: Vec3) -> [Vec<ObjectId>; 2] {
    let model = Arc::new(Model::read(person::glb()).unwrap());
    let hero = project.document().objects()[0].id();
    project.edit(Edit::Remove(hero)).unwrap();
    [("Ann", Vec3::ZERO), ("Bob", bob)].map(|(name, at)| {
        project.add_model(Arc::clone(&model), name, at).unwrap();
        let characters = &project.document().characters;
        characters[characters.len() - 1].bones.clone()
    })
}

fn attach(project: &mut Project, id: ObjectId, to: ObjectId) {
    let to = Some(to);
    project.edit(Edit::Attach { id, to, frame: 0 }).unwrap();
}

fn start(project: &Project) -> Play {
    let characters = &project.document().characters;
    let hero = match characters.first() {
        Some(ann) => ann.bones[0],
        None => project.document().objects()[0].id(),
    };
    Play::new(project.document(), Some(hero), 0.0).unwrap()
}

/// Go to a place, or stand still. What happened on the way.
fn go(play: &mut Play, to: Option<Vec3>, seconds: f32) -> Vec<PlayEvent> {
    let mut events = Vec::new();
    for _ in 0..(seconds * 60.0).round() as u32 {
        let mut controls = STILL;
        if let Some(to) = to {
            let way = (to - play.feet()).with_y(0.0);
            let way = way / way.length().max(0.2);
            let [ahead, right] = play.ways();
            controls.go = Vec2::new(way.dot(right), way.dot(ahead));
        }
        play.step(Duration::from_secs_f32(1.0 / 60.0), controls);
        events.extend(play.events());
    }
    events
}

fn cubes(play: &Play) -> usize {
    let cubes = play.scene().cubes;
    cubes.iter().filter(|c| c.shape != Shape::Bone).count()
}

fn low(z: f32) -> Vec3 {
    Vec3::new(0.0, 0.25, z)
}

#[test]
fn a_coin_is_taken_once_with_all_that_is_on_it() {
    let (mut project, ids) = level(&[
        (Role::Coin, low(1.5)),
        (Role::Solid, Vec3::new(0.0, 0.7, 1.5)),
        (Role::Coin, Vec3::new(0.3, 0.5, 1.5)),
        (Role::Coin, low(6.0)),
    ]);
    attach(&mut project, ids[1], ids[0]);
    attach(&mut project, ids[2], ids[0]);
    let mut play = start(&project);
    let score = play.score();
    assert_eq!((score.coins, score.all_coins, score.lives), (0, 2, None));
    assert!(score.is_game && cubes(&play) == 5);

    let events = go(&mut play, Some(Vec3::Z * 3.0), 4.0);
    assert_eq!(events, [PlayEvent::Coin]);
    assert_eq!((play.score().coins, cubes(&play)), (1, 2));
    assert!(play.touching().is_empty());
    assert!(play.feet().z > 2.8, "nothing is left in the way");
    assert_eq!(project.document().objects().len(), 5);
}

#[test]
fn without_a_goal_the_last_coin_wins() {
    for goal in [false, true] {
        let mut things = vec![(Role::Coin, low(1.0)), (Role::Coin, low(2.0))];
        things.extend(goal.then_some((Role::Goal, low(20.0))));
        let mut play = start(&level(&things).0);
        let events = go(&mut play, Some(Vec3::Z * 5.0), 4.0);
        assert_eq!(events.contains(&PlayEvent::Won), !goal);
        assert_eq!(play.score().phase == Phase::Won, !goal);
    }
}

#[test]
fn a_coin_to_make_more_of_wins_nothing_when_it_is_taken_out() {
    let (project, ids) = level(&[(Role::Coin, low(2.0))]);
    let mut play = start(&project);
    assert!(play.remove(ids[0]));
    assert_eq!(play.score().phase, Phase::Playing);
    let new = [1.0, 9.0].map(|x| play.spawn(ids[0], Vec3::X * x).unwrap());
    let events = go(&mut play, Some(Vec3::X), 1.5);
    assert_eq!(events, [PlayEvent::Coin]);
    // Then the only one that is left goes, and nothing is left to do.
    assert!(play.remove(new[1]));
    assert_eq!(play.score().phase, Phase::Won);
}

#[test]
fn what_comes_later_counts_as_if_it_had_been_there() {
    let (project, _) = level(&[(Role::Coin, low(2.0))]);
    let mut play = start(&project);
    let new = |role: Role| {
        let mut thing = Object::cube(role.name(), Color::WHITE);
        thing.role = role;
        thing
    };
    let door = play.add(new(Role::Door), low(20.0)).unwrap();
    let gone = play.add(new(Role::Door), low(30.0)).unwrap();
    play.add(new(Role::Goal), low(40.0)).unwrap();
    assert_eq!(play.score().lives, None);
    play.add(new(Role::Danger), low(50.0)).unwrap();
    assert_eq!(play.score().lives, Some(3));
    assert!(play.remove(gone));
    let events = go(&mut play, Some(Vec3::Z * 2.0), 2.0);
    assert!(events.contains(&PlayEvent::Door), "{events:?}");
    go(&mut play, None, 1.0);
    assert!(play.place_of(door).is_none(), "it went down");
    assert_eq!(play.score().phase, Phase::Playing, "there is a goal now");
}

#[test]
fn lives_without_end_stay_so_and_the_last_enemy_can_be_taken_out() {
    let (project, ids) = level(&[(Role::Enemy, low(30.0)), (Role::Enemy, low(40.0))]);
    let mut play = start(&project);
    play.set_lives(None);
    let third = play.spawn(ids[0], Vec3::X * 40.0).unwrap();
    assert_eq!(play.score().lives, None);
    for id in [ids[0], ids[1]] {
        play.hurt(id, 9.0, Vec3::X);
    }
    go(&mut play, None, 2.0);
    assert_eq!(play.score().phase, Phase::Playing);
    assert!(play.remove(third));
    go(&mut play, None, 2.0);
    assert_eq!(play.score().phase, Phase::Won);
}

#[test]
fn nobody_plays_as_a_danger() {
    // The enemy comes first, and is what was picked.
    let (mut project, _) = level(&[(Role::Solid, low(9.0))]);
    let [enemy, hero] = people(&mut project, Vec3::Z * 4.0);
    let danger = Edit::SetRole(enemy[0], Role::Danger);
    project.edit(danger).unwrap();
    for picked in [None, Some(enemy[0])] {
        let play = Play::new(project.document(), picked, 0.0).unwrap();
        assert_eq!(play.player(), hero[0]);
    }
    // Without another character, it is something else.
    project.edit(Edit::Remove(hero[0])).unwrap();
    let play = Play::new(project.document(), None, 0.0).unwrap();
    assert_eq!(play.player(), project.document().objects()[0].id());
}

#[test]
fn a_scene_without_roles_is_no_game() {
    let (project, _) = level(&[(Role::Solid, low(3.0)), (Role::Scenery, low(1.0))]);
    let mut play = start(&project);
    let events = go(&mut play, Some(Vec3::Z * 9.0), 3.0);
    assert!(events.is_empty() && !play.score().is_game);
    assert_eq!(play.score().phase, Phase::Playing);
}

#[test]
fn the_player_is_neither_its_own_coin_nor_danger() {
    let (mut project, ids) = level(&[(Role::Coin, low(0.0)), (Role::Danger, low(0.0))]);
    let hero = project.document().objects()[0].id();
    attach(&mut project, ids[0], hero);
    attach(&mut project, ids[1], hero);
    let mut play = start(&project);
    assert!(go(&mut play, None, 0.5).is_empty() && !play.score().is_game);
}

#[test]
fn the_goal_wins_and_then_the_controls_do_nothing() {
    let (project, _) = level(&[(Role::Goal, low(2.0)), (Role::Danger, low(-3.0))]);
    let mut play = start(&project);
    let events = go(&mut play, Some(Vec3::Z * 9.0), 3.0);
    assert_eq!(events, [PlayEvent::Won]);
    let won = play.score();
    assert_eq!((won.phase, won.lives), (Phase::Won, Some(3)));
    assert!((1.0..2.0).contains(&won.seconds), "{}", won.seconds);
    let stood = play.feet();
    assert!(go(&mut play, Some(Vec3::Z * -9.0), 2.0).is_empty());
    assert!(play.feet().distance(stood) < 1e-3 && play.score() == won);

    play.start_over();
    assert_eq!(play.feet(), Vec3::ZERO);
    let score = play.score();
    assert_eq!((score.phase, score.seconds), (Phase::Playing, 0.0));
    let events = go(&mut play, Some(Vec3::Z * 9.0), 3.0);
    assert_eq!(events, [PlayEvent::Won]);
}

#[test]
fn a_flat_goal_on_the_floor_is_reached() {
    let (mut project, _) = level(&[]);
    let mut goal = Object::new(Shape::Plane, "Goal", Color::WHITE).at(Vec3::Z * 3.0);
    goal.role = Role::Goal;
    project.add(goal).unwrap();
    let events = go(&mut start(&project), Some(Vec3::Z * 9.0), 4.0);
    assert_eq!(events, [PlayEvent::Won]);
}

#[test]
fn three_dangers_lose_and_it_goes_on_from_the_start_until_then() {
    let (project, ids) = level(&[
        (Role::Danger, low(2.0)),
        (Role::Coin, low(1.0)),
        (Role::Goal, low(20.0)),
    ]);
    let mut play = start(&project);
    for lives in [2, 1] {
        let mut events = go(&mut play, Some(Vec3::Z * 9.0), 1.6);
        events.retain(|e| *e != PlayEvent::Coin);
        while !events.contains(&PlayEvent::Hurt) {
            events.extend(go(&mut play, Some(Vec3::Z * 9.0), 1.0 / 60.0));
        }
        assert_eq!(play.score().lives, Some(lives));
        let hurt = play.feet();
        // For a moment it can't do anything, and is thrown back.
        go(&mut play, Some(Vec3::Z * 9.0), 1.0);
        assert!(play.feet().z < hurt.z && play.feet().z > -2.0);
        go(&mut play, None, DOWN - 0.7);
        assert!(play.feet().distance(Vec3::ZERO) < 1e-3);
        // What was taken stays taken.
        assert_eq!((play.score().coins, play.score().all_coins), (1, 1));
        go(&mut play, None, 2.0);
    }
    let events = go(&mut play, Some(Vec3::Z * 9.0), 5.0);
    let of_note = |e: &&PlayEvent| ![PlayEvent::Landed, PlayEvent::Bumped].contains(e);
    let events: Vec<_> = events.iter().filter(of_note).collect();
    assert_eq!(events, [&PlayEvent::Hurt, &PlayEvent::Lost]);
    let lost = play.score();
    assert_eq!((lost.phase, lost.lives), (Phase::Lost, Some(0)));
    let lies = play.feet();
    go(&mut play, Some(Vec3::X * 9.0), 1.0);
    assert!(play.feet().distance(lies) < 1e-3 && play.score() == lost);

    play.start_over();
    let score = play.score();
    assert_eq!((score.lives, score.coins), (Some(3), 0));
    assert!(play.stage.object(ids[1]).is_some());
}

/// While it blinks, what hurt it stops it as a wall does.
#[test]
fn a_danger_cant_be_walked_through_while_nothing_hurts() {
    let (mut project, ids) = level(&[(Role::Danger, low(1.5))]);
    let property = Property::Scale;
    let value = Vec3::new(9.0, 4.0, 0.5);
    let (id, frame) = (ids[0], 0);
    let wide = Edit::Set {
        id,
        property,
        frame,
        value,
    };
    project.edit(wide).unwrap();
    let mut play = start(&project);
    let events = go(&mut play, Some(Vec3::Z * 9.0), 1.5);
    assert!(events.contains(&PlayEvent::Hurt));
    while matches!(play.heroes[0].health, Health::Hurt(_)) {
        go(&mut play, None, 1.0 / 60.0);
    }
    let mut hidden = 0;
    let mut frames = 0;
    while matches!(play.heroes[0].health, Health::Safe(_)) {
        let events = go(&mut play, Some(Vec3::Z * 9.0), 1.0 / 60.0);
        assert!(!events.contains(&PlayEvent::Hurt));
        assert!(play.feet().z < 0.76, "{}", play.feet());
        frames += 1;
        hidden += u32::from(cubes(&play) == 1);
    }
    assert!((115..125).contains(&frames), "{frames}");
    assert!((frames / 3..frames * 2 / 3).contains(&hidden), "{hidden}");
    // Leaning on it then, it hurts again.
    let events = go(&mut play, Some(Vec3::Z * 9.0), 0.2);
    assert_eq!(events, [PlayEvent::Hurt]);
    assert_eq!(cubes(&play), 2);
}

#[test]
fn a_danger_that_the_timeline_moves_finds_who_stands_still() {
    let (mut project, ids) = level(&[(Role::Danger, low(3.0))]);
    let (id, property) = (ids[0], Property::Position);
    project.edit(Edit::AddKey(id, property, 0)).unwrap();
    let (frame, value) = (60, low(0.0));
    let set = Edit::Set {
        id,
        property,
        frame,
        value,
    };
    project.edit(set).unwrap();
    let mut play = start(&project);
    assert!(go(&mut play, None, 1.0).is_empty());
    assert!(go(&mut play, None, 1.0).contains(&PlayEvent::Hurt));
}

#[test]
fn it_goes_on_from_the_last_checkpoint_wherever_that_is_now() {
    let (mut project, ids) = level(&[
        (Role::Checkpoint, low(1.5)),
        (Role::Checkpoint, Vec3::new(3.0, 0.25, 1.5)),
        (Role::Danger, Vec3::new(3.0, 0.25, 4.0)),
    ]);
    let (id, property) = (ids[1], Property::Position);
    project.edit(Edit::AddKey(id, property, 0)).unwrap();
    let set = |frame, x| Edit::Set {
        id,
        property,
        frame,
        value: Vec3::new(x, 0.25, 1.5),
    };
    project.edit(set(119, 3.0)).unwrap();
    project.edit(set(120, 3.0)).unwrap();
    let mut play = start(&project);
    let to = Vec3::new(3.0, 0.0, 1.5);
    let events = go(&mut play, Some(Vec3::Z * 1.5), 3.0);
    assert_eq!(events, [PlayEvent::Checkpoint], "once");
    assert_eq!(go(&mut play, Some(to), 5.0), [PlayEvent::Checkpoint]);
    let saved = play.rules.spot.feet;
    // It moves while the player is away.
    play.stage.apply(set(0, 5.0)).unwrap();
    play.stage.apply(set(119, 5.0)).unwrap();
    play.stage.apply(set(120, 5.0)).unwrap();
    let events = go(&mut play, Some(Vec3::new(3.0, 0.0, 4.0)), 2.2);
    assert!(events.contains(&PlayEvent::Hurt));
    while !matches!(play.heroes[0].health, Health::Safe(_)) {
        go(&mut play, None, 1.0 / 60.0);
    }
    let off = play.feet() - saved;
    assert!(off.distance(Vec3::X * 2.0) < 0.01, "{off}");
}

/// Where it flew past, it might not be able to stand.
#[test]
fn a_checkpoint_passed_in_the_air_puts_it_in_its_middle() {
    let (project, _) = level(&[(Role::Checkpoint, Vec3::new(0.0, 1.0, 1.5))]);
    let mut play = start(&project);
    play.heroes[0].feet = Vec3::new(0.0, 2.0, 1.3);
    play.heroes[0].ground = None;
    assert!(go(&mut play, None, 0.5).contains(&PlayEvent::Checkpoint));
    let spot = play.rules.spot;
    assert!(!spot.stood && (spot.feet.z - 1.5).abs() < 1e-3);
}

#[test]
fn the_last_coin_opens_the_doors() {
    let gate = Vec3::new(0.0, 0.25, 4.0);
    let (mut project, ids) = level(&[
        (Role::Coin, low(1.2)),
        (Role::Coin, low(2.2)),
        (Role::Door, gate),
        (Role::Solid, gate),
        (Role::Goal, low(20.0)),
    ]);
    // Attached to something on its side, it still goes down.
    let (id, frame) = (ids[3], 0);
    for (property, value) in [
        (Property::Rotation, Vec3::Z * 90.0),
        (Property::Position, Vec3::new(9.0, 3.0, 0.0)),
    ] {
        let set = Edit::Set {
            id,
            property,
            frame,
            value,
        };
        project.edit(set).unwrap();
    }
    attach(&mut project, ids[2], ids[3]);
    let mut play = start(&project);
    let height = |play: &Play| {
        let door = play.stage.placed(ids[2], play.frame);
        door.map(|door| door.cube.position)
    };
    let to = Some(Vec3::Z * 9.0);
    while play.score().coins == 0 {
        go(&mut play, to, 1.0 / 60.0);
    }
    let shut = height(&play).unwrap();
    assert!(shut.distance(gate) < 1e-3, "one isn't enough");
    let mut events = Vec::new();
    while play.score().coins == 1 {
        events.extend(go(&mut play, to, 1.0 / 60.0));
    }
    assert_eq!(events, [PlayEvent::Coin, PlayEvent::Door]);
    go(&mut play, to, 0.4);
    let half = height(&play).unwrap();
    assert!((half - gate - Vec3::NEG_Y * 0.25).length() < 0.03, "{half}");
    go(&mut play, to, 0.5);
    assert_eq!(height(&play), None);
    go(&mut play, to, 6.0);
    assert!(play.feet().z > 5.0, "{}", play.feet());
}

#[test]
fn a_door_stays_shut_without_coins() {
    let (project, _) = level(&[(Role::Door, low(2.0))]);
    let mut play = start(&project);
    let events = go(&mut play, Some(Vec3::Z * 9.0), 4.0);
    assert!(events.is_empty() && play.feet().z < 1.3);
}

#[test]
fn jumps_and_landings_are_told() {
    let (project, _) = level(&[]);
    let mut play = start(&project);
    let jump = Controls {
        jump: true,
        ..STILL
    };
    play.step(Duration::from_millis(16), jump);
    assert_eq!(play.events(), [PlayEvent::Jumped]);
    assert_eq!(play.happened().len(), 1);
    assert_eq!(go(&mut play, None, 2.0), [PlayEvent::Landed]);
}

/// Someone else, who walks into the way or is there to be found.
#[test]
fn a_character_can_be_a_danger_or_a_coin() {
    for role in [Role::Danger, Role::Coin] {
        let (mut project, ids) = level(&[(Role::Solid, low(9.0))]);
        let [_, bones] = people(&mut project, Vec3::Z * 2.0);
        project.edit(Edit::SetRole(bones[0], role)).unwrap();
        // With a hat, on its last bone.
        attach(&mut project, ids[0], bones[bones.len() - 1]);
        let mut play = start(&project);
        assert_eq!(play.score().all_coins, u32::from(role == Role::Coin));
        let events = go(&mut play, Some(Vec3::Z * 9.0), 2.0);
        if role == Role::Danger {
            assert!(events.contains(&PlayEvent::Hurt));
            assert_eq!(play.scene().skins.len(), 2);
        } else {
            assert_eq!(events, [PlayEvent::Coin, PlayEvent::Won]);
            assert!(play.scene().skins.len() == 1 && cubes(&play) == 0);
        }
    }
}

/// A bone can't go without the others, but what it holds can.
#[test]
fn what_a_hand_holds_can_be_taken() {
    let (mut project, ids) = level(&[(Role::Solid, low(1.5))]);
    let [_, bones] = people(&mut project, Vec3::X * 5.0);
    let hand = bones[bones.len() - 1];
    project.edit(Edit::SetRole(hand, Role::Coin)).unwrap();
    attach(&mut project, ids[0], hand);
    let mut play = start(&project);
    assert_eq!(play.score().all_coins, 1);
    let events = go(&mut play, Some(Vec3::Z * 3.0), 2.0);
    assert_eq!(events, [PlayEvent::Coin, PlayEvent::Won]);
    assert_eq!((play.scene().skins.len(), cubes(&play)), (2, 0));
}

#[test]
fn a_character_that_blinks_is_left_out_whole() {
    let (mut project, ids) = level(&[(Role::Danger, low(9.0))]);
    let model = Arc::new(Model::read(person::glb()).unwrap());
    project.add_model(model, "Ann", Vec3::X * 5.0).unwrap();
    let mut play = Play::new(project.document(), None, 0.0).unwrap();
    assert!(!play.heroes[0].own.contains(&ids[0]));
    play.heroes[0].health = Health::Safe(SAFE - BLINK * 1.5);
    assert!(play.scene().skins.is_empty());
    play.heroes[0].health = Health::Safe(SAFE - BLINK * 0.5);
    assert_eq!(play.scene().skins.len(), 1);
}

#[test]
fn it_falls_limp_when_hurt_and_gets_up_at_the_checkpoint() {
    let (mut project, _) = level(&[
        (Role::Checkpoint, low(1.0)),
        (Role::Danger, low(3.0)),
        (Role::Loose, low(3.6)),
    ]);
    people(&mut project, Vec3::X * 9.0);
    let mut play = start(&project);
    let ahead = Some(Vec3::Z * 9.0);
    while !go(&mut play, ahead, 1.0 / 60.0).contains(&PlayEvent::Hurt) {}
    assert!(play.is_limp());
    go(&mut play, ahead, DOWN - 0.1);
    assert!(play.is_limp(), "the controls do nothing");
    go(&mut play, None, 0.2);
    assert!(!play.is_limp());
    let spot = play.feet();
    assert!((0.2..1.4).contains(&spot.z) && spot.y < 1e-3, "{spot}");
    go(&mut play, None, 1.0);
    let hips = play.stage.placed(play.player(), play.frame).unwrap().joint;
    assert!((hips - spot).with_y(0.0).length() < 0.1 && hips.y > 0.5);

    // With no lives left it stays down.
    play.rules.score.lives = Some(1);
    play.heroes[0].health = Health::Well;
    while !go(&mut play, ahead, 1.0 / 60.0).contains(&PlayEvent::Lost) {}
    go(&mut play, ahead, 2.0);
    assert!(play.is_limp() && play.score().phase == Phase::Lost);
    play.start_over();
    assert!(!play.is_limp() && play.feet().length() < 1e-3);
}
