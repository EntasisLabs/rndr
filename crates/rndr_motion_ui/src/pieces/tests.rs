use std::time::Duration;

use rndr_motion::glam::Vec2;
use rndr_motion::{Controls, ObjectId, Phase, Play, PlayEvent, Project};

use super::*;

/// Someone this tall and as wide as a character is, at `at`, with `pieces`.
fn level(tall: f32, at: Vec3, pieces: &[(Piece, Vec3)]) -> Play {
    let mut project = Project::default();
    let mut hero = Object::cube("Hero", Color::WHITE).at(at + Vec3::Y * tall / 2.0);
    hero.scale = Track::new(Vec3::new(0.32, 1.0, 0.32) * tall);
    project.add(hero).unwrap();
    let document = project.document();
    let kit = Kit::new(Some(tall), document.fps(), document.last_frame());
    for (piece, at) in pieces {
        let mut parts = piece.parts(kit);
        for (object, on) in &mut parts {
            if on.is_none() {
                *object = object.clone().at(object.position.at(0.0) + *at * kit.size);
            }
        }
        project.add_group(parts).unwrap();
    }
    Play::new(project.document(), Some(ObjectId(1)), 0.0).unwrap()
}

/// Walk to a place, and say what happened on the way.
fn head(play: &mut Play, to: Vec3, seconds: f32) -> Vec<PlayEvent> {
    let mut events = Vec::new();
    for _ in 0..(seconds * 60.0) as u32 {
        let (sin, cos) = play.scene().camera.yaw.sin_cos();
        let way = to - play.feet();
        let near = way.with_y(0.0).length() < 0.05;
        let way = way.with_y(0.0).normalize_or_zero();
        let right = way.dot(Vec3::new(cos, 0.0, -sin));
        let ahead = way.dot(Vec3::new(-sin, 0.0, -cos));
        let go = if near {
            Vec2::ZERO
        } else {
            Vec2::new(right, ahead)
        };
        let controls = Controls {
            go,
            ..Controls::default()
        };
        play.step(Duration::from_secs_f32(1.0 / 60.0), controls);
        events.extend(play.events());
    }
    events
}

#[test]
fn the_ramp_and_the_stairs_can_be_walked_up_onto_a_platform_and_down() {
    for tall in [1.6, 1.8, 2.2, 3.0, 4.6] {
        let size = Kit::new(Some(tall), 30, 120).size;
        for piece in [Piece::Ramp, Piece::Stairs] {
            let platform = (Piece::Platform, Vec3::NEG_Z * 3.0);
            let start = Vec3::Z * 2.6 * size;
            let mut play = level(tall, start, &[(piece, Vec3::ZERO), platform]);
            let events = head(&mut play, Vec3::NEG_Z * 3.0 * size, 7.0);
            let feet = play.feet();
            assert!((feet.y - size).abs() < 0.02, "{piece:?} for {tall}: {feet}");
            assert!(play.is_on_ground() && !events.contains(&PlayEvent::Jumped));
            let events = head(&mut play, start, 7.0);
            assert_eq!(play.feet().y, 0.0);
            assert!(
                !events.contains(&PlayEvent::Landed),
                "it doesn't fall down them"
            );
        }
    }
}

#[test]
fn a_platform_is_as_high_as_a_jump_and_a_wall_is_higher() {
    // In heights, what a character with animations jumps.
    const JUMP: f32 = 0.68;
    for tall in (10..60).map(|tall| tall as f32 * 0.1) {
        let size = Kit::new(Some(tall), 30, 120).size;
        assert!(HIGH * size < JUMP * tall, "{tall}");
        assert!(2.5 * size > JUMP * tall, "{tall}");
    }
}

#[test]
fn a_mover_takes_along_who_stands_on_it_and_meets_the_platforms() {
    let ends = [-4.0, 4.0].map(|x| (Piece::Platform, Vec3::X * x));
    let start = Vec3::new(-1.5, 1.0, 0.0);
    let mut play = level(1.8, start, &[(Piece::Mover, Vec3::ZERO), ends[0], ends[1]]);
    let mut went: f32 = 0.0;
    for second in 1..=8 {
        for _ in 0..60 {
            play.step(Duration::from_secs_f32(1.0 / 60.0), Controls::default());
            assert!((play.feet().y - 1.0).abs() < 0.01, "{}", play.feet());
        }
        went = went.max(play.feet().x);
        if second % 4 == 0 {
            assert!((play.feet().x - start.x).abs() < 0.1, "back again");
        }
    }
    assert!((went - 1.5).abs() < 0.1, "{went}");
    // From there it is a step onto the other platform.
    for _ in 0..90 {
        play.step(Duration::from_secs_f32(1.0 / 60.0), Controls::default());
    }
    let events = head(&mut play, Vec3::new(4.0, 1.0, 0.0), 2.0);
    assert!(
        (play.feet() - Vec3::new(4.0, 1.0, 0.0)).length() < 0.2,
        "{}",
        play.feet()
    );
    assert!(!events.contains(&PlayEvent::Landed));
}

#[test]
fn coins_open_the_door_and_the_goal_wins() {
    let z = |z: f32| Vec3::Z * z;
    let pieces = [
        (Piece::CoinRow, z(2.0)),
        (Piece::Door, z(6.0)),
        (Piece::Checkpoint, z(9.0)),
        (Piece::Goal, z(13.0)),
    ];
    let mut play = level(1.8, Vec3::ZERO, &pieces);
    assert_eq!(play.score().all_coins, 5);
    head(&mut play, z(12.0), 5.0);
    assert!(play.feet().z < 5.8, "the door is shut: {}", play.feet());
    let mut events = head(&mut play, Vec3::new(-2.5, 0.0, 2.0), 3.0);
    events.extend(head(&mut play, Vec3::new(2.5, 0.0, 2.0), 4.0));
    let coins = play.score().coins;
    assert_eq!(coins, 5);
    assert!(events.contains(&PlayEvent::Door));
    head(&mut play, z(4.0), 3.0);
    let events = head(&mut play, z(13.0), 9.0);
    assert!(events.contains(&PlayEvent::Checkpoint));
    assert_eq!(play.score().phase, Phase::Won, "{}", play.feet());
}

#[test]
fn the_hammer_and_the_lava_hurt_and_leave_a_way() {
    let hurt = |piece, to| {
        let mut play = level(1.8, Vec3::Z * 3.0, &[(piece, Vec3::ZERO)]);
        head(&mut play, to, 5.0).contains(&PlayEvent::Hurt)
    };
    assert!(hurt(Piece::Hammer, Vec3::ZERO), "waiting under it");
    assert!(hurt(Piece::Lava, Vec3::NEG_Z * 3.0));
    // At the right moment it is a walk.
    let passes = (0..20).any(|wait| {
        let mut play = level(1.8, Vec3::Z * 1.6, &[(Piece::Hammer, Vec3::ZERO)]);
        let here = play.feet();
        head(&mut play, here, wait as f32 * 0.1);
        let events = head(&mut play, Vec3::NEG_Z * 2.0, 3.0);
        !events.contains(&PlayEvent::Hurt) && play.feet().z < -1.5
    });
    assert!(passes);
}

#[test]
fn crates_stay_stacked_until_they_are_pushed() {
    let mut play = level(1.8, Vec3::Z * 3.0, &[(Piece::Crates, Vec3::ZERO)]);
    let places = |play: &Play| -> Vec<Vec3> {
        let cubes = &play.scene().cubes;
        cubes[1..].iter().map(|cube| cube.position).collect()
    };
    let before = places(&play);
    head(&mut play, Vec3::Z * 3.0, 2.0);
    for (now, was) in places(&play).iter().zip(&before) {
        assert!(now.distance(*was) < 0.05, "{now} {was}");
    }
    head(&mut play, Vec3::NEG_Z * 2.0, 4.0);
    assert!(places(&play)[0].distance(before[0]) > 0.2);
}

#[test]
fn pieces_stand_on_the_ground_and_start_over_without_a_jump() {
    for last in [1, 45, 120, 1800] {
        for piece in Piece::ALL {
            let parts = piece.parts(Kit::new(None, 30, last));
            let mut project = Project::default();
            project.edit(rndr_motion::Edit::SetLastFrame(last)).unwrap();
            project.add_group(parts).unwrap();
            let document = project.document();
            let ids: Vec<_> = document.objects().iter().map(Object::id).collect();
            let [low, _] = document.bounds(&ids, 0.0).unwrap();
            let floats = matches!(piece, Piece::CoinRow | Piece::CoinArc);
            // The numbers of a piece that is one whole are those of the grid.
            let first = document.objects()[0].position.at(0.0);
            let alone = matches!(piece, Piece::Crates) || floats;
            assert!(alone || first == Vec3::ZERO, "{piece:?} {first}");
            assert!(floats || low.y.abs() < 1e-3, "{piece:?} {low}");
            for id in &ids {
                let [a, b] = [0.0, last as f32].map(|frame| document.placed(*id, frame).unwrap());
                assert!(a.cube.position.distance(b.cube.position) < 1e-3);
                assert!(a.cube.rotation.angle_between(b.cube.rotation) < 1e-2);
            }
        }
    }
}
