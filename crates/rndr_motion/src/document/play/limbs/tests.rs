use super::*;
use crate::{Ease, Key, Project};

/// Someone 2 high with two legs and two arms, and nothing else.
fn someone(role: Role) -> Vec<(Object, Option<usize>)> {
    let part = |name: String, at: Vec3, degrees: f32| {
        let mut part = Object::cube(name, Color::WHITE).at(at);
        part.scale = Track::new(Vec3::splat(0.1));
        part.rotation = Track::new(Vec3::X * degrees);
        part
    };
    let mut hips = part("Someone".into(), Vec3::Y, 0.0);
    hips.role = role;
    let chest = part("Chest".into(), Vec3::Y * 0.6, 0.0);
    let mut head = part("Head".into(), Vec3::Y * 0.35, 0.0);
    head.scale = Track::new(Vec3::splat(0.1));
    let mut parts = vec![(hips, None), (chest, Some(0)), (head, Some(1))];
    for (side, x) in [("Left", 0.12), ("Right", -0.12)] {
        let mut put = |on: usize, name: &str, at: Vec3, degrees: f32| {
            parts.push((part(format!("{side} {name}"), at, degrees), Some(on)));
            parts.len() - 1
        };
        let thigh = put(0, "thigh", Vec3::new(x, -0.05, 0.0), -4.0);
        let shin = put(thigh, "shin", Vec3::Y * -0.45, 8.0);
        put(shin, "foot", Vec3::Y * -0.45, -4.0);
        let upper = put(1, "upper arm", Vec3::new(x * 2.0, 0.1, 0.0), 0.0);
        put(upper, "forearm", Vec3::Y * -0.3, -8.0);
    }
    parts
}

fn game() -> (Play, impl Fn(&Play, &str) -> Vec3) {
    let mut project = Project::default();
    project.add_group(someone(Role::Solid)).unwrap();
    let play = Play::new(project.document(), None, 0.0).unwrap();
    (play, |play: &Play, name: &str| {
        play.place_of(play.find(name).unwrap()).unwrap()
    })
}

fn key(frame: u32, value: Vec3) -> Key {
    Key {
        frame,
        value,
        ease: Ease::default(),
    }
}

const FRAME: Duration = Duration::from_micros(16_667);

fn ahead(run: bool) -> Controls {
    Controls {
        go: Vec2::Y,
        run,
        ..Controls::default()
    }
}

#[test]
fn feet_stay_where_they_are_put_and_out_of_the_floor() {
    for run in [false, true] {
        let (mut play, at) = game();
        let rest = at(&play, "Left foot").y;
        for _ in 0..90 {
            play.step(FRAME, ahead(run));
        }
        let (mut steps, mut high, mut slid) = (0, 0.0f32, 0.0f32);
        let mut stood = 0;
        for _ in 0..120 {
            let was = at(&play, "Left foot");
            let hips = at(&play, "Someone");
            play.step(FRAME, ahead(run));
            let now = at(&play, "Left foot");
            steps += play
                .events()
                .iter()
                .filter(|e| **e == PlayEvent::Stepped)
                .count();
            assert!(now.y > rest - 0.02, "{now} is in the floor");
            high = high.max(now.y - rest);
            if was.y.max(now.y) < rest + 0.01 {
                let went = at(&play, "Someone").distance(hips);
                slid += now.distance(was) / went;
                stood += 1;
            }
        }
        assert!((4..12).contains(&steps), "{steps} steps in two seconds");
        assert!(high > 0.05, "{high}");
        assert!(stood > 15, "{stood}");
        assert!(slid / (stood as f32) < 0.2, "{}", slid / stood as f32);
    }
}

#[test]
fn it_goes_on_without_jerks_and_stands_as_it_was_posed() {
    let (mut play, at) = game();
    let names = ["Left foot", "Right shin", "Left forearm", "Right forearm"];
    let from = |play: &Play| names.map(|name| at(play, name) - play.feet());
    let rest = from(&play);
    let mut was = rest;
    for frame in 0..400 {
        let controls = match frame {
            0..60 => ahead(false),
            60..120 => ahead(true),
            120 | 240 => Controls {
                jump: frame == 120,
                punch: frame == 240,
                ..ahead(true)
            },
            121..180 => ahead(true),
            _ => Controls::default(),
        };
        play.step(FRAME, controls);
        let now = from(&play);
        for ((now, was), name) in now.iter().zip(was).zip(names) {
            // A running foot passes twice as fast as it runs, and a fist is faster.
            assert!(
                now.distance(was) < 0.45,
                "{name} on {frame}: {}",
                now.distance(was)
            );
            assert!(now.is_finite());
        }
        was = now;
    }
    for (now, rest) in from(&play).iter().zip(rest) {
        // It breathes.
        assert!(now.distance(rest) < 0.05, "{now} and not {rest}");
    }
}

#[test]
fn a_punch_reaches_out() {
    let (mut play, at) = game();
    let mut far = 0.0f32;
    for frame in 0..40 {
        let controls = Controls {
            punch: frame == 1,
            ..Controls::default()
        };
        play.step(FRAME, controls);
        let way = Quat::from_rotation_y(play.heroes[0].facing) * Vec3::Z;
        far = far.max((at(&play, "Right forearm") - play.feet()).dot(way));
    }
    assert!(far > 0.25, "{far}");
}

#[test]
fn limbs_that_the_timeline_moves_are_left_to_it() {
    let has = |keyed: bool, name: &str| {
        let mut parts = someone(Role::Solid);
        if keyed {
            let shin = &mut parts[4].0;
            shin.rotation = Track::with_keys(vec![key(0, Vec3::ZERO), key(30, Vec3::X * 40.0)]);
        }
        parts[3].0.name = name.into();
        let mut project = Project::default();
        project.add_group(parts).unwrap();
        let play = Play::new(project.document(), None, 0.0).unwrap();
        play.heroes[0].limbs.is_some()
    };
    assert!(has(false, "Left thigh"));
    assert!(has(false, "left thigh 2"));
    assert!(!has(false, "Leg"));
    assert!(!has(true, "Left thigh"));
}

/// One that the timeline takes there and back walks on the way.
#[test]
fn an_enemy_on_its_rounds_walks() {
    let mut project = Project::default();
    project
        .add(Object::cube("Hero", Color::WHITE).at(Vec3::X * 90.0))
        .unwrap();
    let mut parts = someone(Role::Enemy);
    parts[0].0.position =
        Track::with_keys(vec![key(0, Vec3::Y), key(120, Vec3::new(0.0, 1.0, 6.0))]);
    project.add_group(parts).unwrap();
    let mut play = Play::new(project.document(), None, 0.0).unwrap();
    let [foot, hips] = ["Left foot", "Someone"].map(|name| play.find(name).unwrap());
    let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
    for _ in 0..180 {
        play.step(FRAME, Controls::default());
        let off = play.place_of(foot).unwrap().z - play.place_of(hips).unwrap().z;
        (low, high) = (low.min(off), high.max(off));
    }
    assert!(high - low > 0.3, "{low} to {high}");
}
