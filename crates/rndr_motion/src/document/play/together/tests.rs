use super::*;
use crate::Project;

const STILL: Controls = Controls {
    go: Vec2::ZERO,
    run: false,
    jump: false,
    punch: false,
    block: false,
};
const PUNCH: Controls = Controls {
    punch: true,
    ..STILL
};

fn cube(project: &mut Project, name: &str, at: [f32; 3], role: Role) -> ObjectId {
    let mut cube = Object::cube(name, Color::WHITE).at(at.into());
    cube.role = role;
    project.add(cube).unwrap()
}

/// Two heroes side by side, and what else there is.
fn two(others: &[(&str, [f32; 3], Role)]) -> (Play, [ObjectId; 2]) {
    let mut project = Project::default();
    let one = cube(&mut project, "Ann", [1.0, 0.5, 0.0], Role::Hero);
    let other = cube(&mut project, "Bo", [-1.0, 0.5, 0.0], Role::Hero);
    for (name, at, role) in others {
        cube(&mut project, name, *at, *role);
    }
    let play = Play::new(project.document(), None, 0.0).unwrap();
    (play, [one, other])
}

fn wait(play: &mut Play, seconds: f32, controls: &[Controls]) -> Vec<Happening> {
    let mut all = Vec::new();
    for _ in 0..(seconds * 60.0) as u32 {
        play.step_all(Duration::from_secs_f32(1.0 / 60.0), controls);
        all.extend(play.happened());
    }
    all
}

fn tough(play: &mut Play, who: ObjectId, health: f32) {
    let strength = Strength {
        health,
        ..Strength::default()
    };
    assert!(play.set_strength(who, strength));
}

#[test]
fn each_goes_by_their_own_controls() {
    let (mut play, [one, other]) = two(&[]);
    assert_eq!(play.heroes(), [one, other]);
    let from = [one, other].map(|id| play.feet_of(id).unwrap());
    let ahead = Controls {
        go: Vec2::Y,
        ..STILL
    };
    wait(&mut play, 1.0, &[STILL, ahead]);
    assert!(play.feet_of(one).unwrap().distance(from[0]) < 0.01);
    assert!(play.feet_of(other).unwrap().z > from[1].z + 0.5);
    // What there are no controls for stands still.
    let was = play.feet_of(other).unwrap();
    wait(&mut play, 1.0, &[ahead]);
    assert!(play.feet_of(one).unwrap().z > 0.5);
    assert!(play.feet_of(other).unwrap().distance(was) < 0.3);
}

#[test]
fn they_stay_near_and_in_the_picture() {
    let (mut play, ids) = two(&[]);
    let away = |x: f32| Controls {
        go: Vec2::X * x,
        run: true,
        ..STILL
    };
    wait(&mut play, 8.0, &[away(-1.0), away(1.0)]);
    let feet = ids.map(|id| play.feet_of(id).unwrap());
    let apart = feet[0].distance(feet[1]);
    assert!((7.0..9.3).contains(&apart), "{apart}");
    let camera = play.scene().camera;
    for feet in feet {
        let way = (feet - camera.eye()).normalize();
        let ahead = (camera.target - camera.eye()).normalize();
        assert!(way.dot(ahead) > 0.8, "{way} {ahead}");
    }
    // And through each other they don't go.
    wait(&mut play, 6.0, &[away(1.0), away(-1.0)]);
    let feet = ids.map(|id| play.feet_of(id).unwrap());
    assert!(feet[0].distance(feet[1]) > 0.7, "{feet:?}");
}

#[test]
fn a_view_from_somewhere_stays_there() {
    let (mut play, [one, _]) = two(&[]);
    let off = Vec3::new(-9.0, 4.0, 0.0);
    play.view_from(Some(off));
    let ahead = Controls {
        go: Vec2::X,
        ..STILL
    };
    wait(&mut play, 1.0, &[ahead, ahead]);
    let camera = play.scene().camera;
    let from = (camera.eye() - camera.target).normalize();
    assert!(from.distance(off.normalize()) < 1e-3, "{from}");
    // From the right, to the right is back.
    assert!(play.feet_of(one).unwrap().z.abs() > 0.5);
}

#[test]
fn health_goes_down_until_someone_lies_there() {
    let (mut play, [one, other]) = two(&[("Rock", [9.0, 0.5, 0.0], Role::Danger)]);
    tough(&mut play, one, 3.0);
    assert_eq!(play.healths().len(), 1);
    assert!(play.hurt(one, 1.0, Vec3::X));
    let hit = play.happened().last().copied().unwrap();
    assert_eq!((hit.event, hit.who), (PlayEvent::Hit, Some(one)));
    assert_eq!((play.health(one), play.score().lives), (2.0, Some(3)));
    assert!(!play.hurt(one, 1.0, Vec3::X), "not twice at once");
    wait(&mut play, 0.6, &[]);
    play.heal(one, 9.0);
    assert_eq!(play.health(one), 3.0);
    assert!(play.hurt(one, 5.0, Vec3::X) && play.is_down(one));
    assert_eq!((play.health(one), play.score().lives), (0.0, Some(2)));
    // The friend goes on in the meantime, and that is where the other gets up.
    let go = Controls {
        go: Vec2::Y,
        ..STILL
    };
    let all = wait(&mut play, 2.3, &[go, go]);
    assert!(all.iter().any(|it| it.event == PlayEvent::Revived));
    assert!(!play.is_down(one) && play.health(one) == 3.0);
    let feet = [one, other].map(|id| play.feet_of(id).unwrap());
    assert!(feet[0].distance(feet[1]) < 2.0 && feet[0].z > 1.0);
}

#[test]
fn it_is_lost_when_nobody_is_left_and_a_friend_can_help() {
    let (mut play, [one, other]) = two(&[]);
    play.set_lives(Some(1));
    play.hurt(one, 9.0, Vec3::X);
    wait(&mut play, 4.0, &[]);
    assert!(play.is_down(one) && play.score().phase == Phase::Playing);
    let lies = play.feet_of(one).unwrap();
    assert!(play.revive(one) && !play.is_down(one) && !play.revive(one));
    wait(&mut play, 3.0, &[]);
    assert!(play.feet_of(one).unwrap().distance(lies) < 0.7);
    for who in [one, other] {
        assert!(play.hurt(who, 9.0, Vec3::X));
    }
    wait(&mut play, 2.5, &[]);
    assert_eq!(play.score().phase, Phase::Lost);
}

#[test]
fn one_can_leave_but_not_the_last() {
    let (mut play, [one, other]) = two(&[("Crate", [4.0, 0.5, 4.0], Role::Loose)]);
    assert!(play.remove(one));
    assert_eq!((play.heroes(), play.player()), (vec![other], other));
    assert!(!play.remove(other) && play.place_of(one).is_none());
    let from = play.feet_of(other).unwrap();
    let go = Controls {
        go: Vec2::Y,
        ..STILL
    };
    wait(&mut play, 1.0, &[go]);
    assert!(play.feet_of(other).unwrap().distance(from) > 0.5);
    play.start_over();
    assert_eq!(play.heroes().len(), 2);
}

#[test]
fn holding_the_arms_up_keeps_most_of_a_hit_off() {
    let enemy = ("Thug", [1.0, 0.5, 1.6], Role::Enemy);
    let (mut play, [one, _]) = two(&[enemy]);
    tough(&mut play, one, 10.0);
    let block = Controls {
        block: true,
        ..STILL
    };
    let all = wait(&mut play, 3.0, &[block]);
    let count = |event| all.iter().filter(|it| it.event == event).count() as f32;
    let blocked = count(PlayEvent::Blocked);
    assert!(blocked >= 1.0 && count(PlayEvent::Hit) == 0.0);
    assert!((play.health(one) - (10.0 - blocked * 0.2)).abs() < 0.01);
    assert!(play.is_guarding(one));
}

#[test]
fn attacks_differ_and_rivals_hit_each_other() {
    let enemies = [
        ("A", [1.0, 0.5, 1.4], Role::Enemy),
        ("B", [1.0, 0.5, -1.4], Role::Enemy),
    ];
    let (mut play, [one, other]) = two(&enemies);
    let all = play.enemies();
    for who in &all {
        tough(&mut play, *who, 5.0);
    }
    assert!(play.attack(one, Attack::spin()));
    wait(&mut play, 0.5, &[]);
    assert_eq!([play.health(all[0]), play.health(all[1])], [4.0, 4.0]);
    for who in all {
        assert!(play.remove(who));
    }
    assert_eq!(play.score().all_enemies, 0);

    play.place(one, Vec3::ZERO);
    play.place(other, Vec3::Z * 1.2);
    tough(&mut play, other, 5.0);
    wait(&mut play, 1.0, &[PUNCH]);
    assert_eq!(play.health(other), 5.0);
    play.set_rivals(true);
    let kick = Attack {
        damage: 2.0,
        ..Attack::kick()
    };
    play.set_punch(one, kick);
    play.step_all(Duration::from_millis(16), &[PUNCH]);
    wait(&mut play, 1.0, &[]);
    assert_eq!(play.health(other), 3.0);
}

#[test]
fn waves_come_and_only_the_rules_say_when_it_is_won() {
    let (mut play, [one, _]) = two(&[
        ("Thug", [5.0, 0.5, 5.0], Role::Enemy),
        ("Crate", [-5.0, 0.5, 5.0], Role::Loose),
        ("Coin", [-9.0, 0.5, 5.0], Role::Coin),
    ]);
    let [thug, crate_, coin] = ["Thug", "Crate", "Coin"].map(|name| play.find(name).unwrap());
    play.keep_going();
    assert!(play.remove(thug) && play.enemies().is_empty());
    let new: Vec<ObjectId> = (0..3)
        .map(|at| {
            let place = Vec3::new(20.0 + 2.0 * at as f32, 0.0, 20.0);
            let new = play.spawn(thug, place).unwrap();
            assert!(play.feet_of(new).unwrap().distance(place) < 0.05);
            new
        })
        .collect();
    assert_eq!((play.enemies(), play.score().all_enemies), (new.clone(), 3));
    // From so far away none would see them.
    wait(&mut play, 1.0, &[]);
    let far = |play: &Play, id| play.feet_of(id).unwrap().distance(play.feet());
    let before = far(&play, new[0]);
    assert!(play.rouse(new[0]));
    wait(&mut play, 2.0, &[]);
    assert!(far(&play, new[0]) < before - 1.0);
    assert!(far(&play, new[1]) > 20.0);
    assert_eq!(play.enemies_near(Vec3::new(22.0, 0.0, 20.0), 3.0).len(), 2);
    for id in new {
        play.hurt(id, 9.0, Vec3::X);
    }
    assert_eq!((play.score().beaten, play.enemies().len()), (3, 0));
    wait(&mut play, 6.0, &[]);
    assert_eq!(play.score().phase, Phase::Playing);

    let new = play.spawn(crate_, Vec3::new(3.0, 4.0, 0.0)).unwrap();
    wait(&mut play, 2.0, &[]);
    let at = play.place_of(new).unwrap();
    assert!((at.y - 0.5).abs() < 0.05, "it fell: {at}");
    play.spawn(coin, play.feet_of(one).unwrap()).unwrap();
    assert_eq!(play.score().all_coins, 2);
    wait(&mut play, 0.1, &[]);
    assert_eq!(
        (play.score().coins, play.score().phase),
        (1, Phase::Playing)
    );
    let ball = Object::new(Shape::Sphere, "Ball", Color::WHITE);
    let ball = play.add(ball, Vec3::Y * 3.0).unwrap();
    assert_eq!(play.place_of(ball), Some(Vec3::Y * 3.0));
    play.win();
    assert_eq!(play.score().phase, Phase::Won);
}

#[test]
fn enemies_go_after_who_is_near_and_still_stands() {
    let (mut play, [one, other]) = two(&[("Thug", [1.0, 0.5, 3.0], Role::Enemy)]);
    let thug = play.enemies()[0];
    play.place(other, Vec3::new(1.0, 0.0, 5.5));
    play.set_lives(Some(1));
    for who in [one, other] {
        tough(&mut play, who, 100.0);
    }
    let gap = |play: &Play, id| {
        play.feet_of(id)
            .unwrap()
            .distance(play.feet_of(thug).unwrap())
    };
    wait(&mut play, 5.0, &[]);
    assert!(play.health(one).min(play.health(other)) < 100.0);
    // Not while they reel from the last hit.
    while !play.hurt(one, 1e3, Vec3::NEG_Z) {
        wait(&mut play, 0.1, &[]);
    }
    wait(&mut play, 6.0, &[]);
    let far = gap(&play, other);
    assert!(far < 1.6, "{far} {:?} {:?}", play.enemies(), play.score());
    assert!(play.health(other) < 100.0);
}

/// How much is left of what is called that.
fn left(play: &Play, name: &str) -> f32 {
    let id = play.find(name).unwrap();
    let all = &play.stage.objects;
    let at = all.iter().position(|object| object.id == id).unwrap();
    play.scene().cubes[at].look.opacity
}

#[test]
fn what_hides_a_hero_fades_for_the_view_that_is_shown() {
    // Before Bo, and only for who looks from the front.
    let (mut play, _) = two(&[("Sign", [-1.3, 0.9, -2.0], Role::Scenery)]);
    let [front, back] = [-6.0, 6.0].map(|z| Some(Vec3::new(0.0, 1.0, z)));
    let step = |play: &mut Play, by: u64| {
        play.step_all(Duration::from_millis(by), &[]);
    };
    play.view_from(back);
    for _ in 0..60 {
        step(&mut play, 16);
    }
    assert_eq!(left(&play, "Sign"), 1.0);
    // Going there after the step is as good as before it.
    step(&mut play, 16);
    play.view_from(front);
    let first = left(&play, "Sign");
    assert!((first - 0.895).abs() < 0.002, "{first}");
    // Looking about before settling for that changes nothing, and neither does asking.
    for _ in 0..5 {
        play.view_from(back);
        assert_eq!(left(&play, "Sign"), 1.0);
        play.view_from(front);
        assert_eq!(left(&play, "Sign"), first);
    }
    // While no time goes by, nothing fades.
    for _ in 0..5 {
        step(&mut play, 0);
        assert_eq!(left(&play, "Sign"), first);
    }
    // A turn of the view between two steps doesn't count twice.
    play.view_from(front);
    step(&mut play, 16);
    let second = left(&play, "Sign");
    let next = first + (0.22 - first) * (1.0 - (-9.0_f32 * 0.016).exp());
    assert!((second - next).abs() < 1e-4, "{second} {next}");
    // Nor does it matter whether each step is looked at.
    for _ in 0..60 {
        step(&mut play, 16);
    }
    assert!(left(&play, "Sign") < 0.23);
    step(&mut play, 16);
    play.view_from(back);
    assert!(left(&play, "Sign") > 0.3);
    for _ in 0..60 {
        step(&mut play, 16);
    }
    assert_eq!(left(&play, "Sign"), 1.0);
}
