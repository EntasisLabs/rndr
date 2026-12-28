use super::super::tests::{character, go, made, play, stage, AHEAD, LEAP, STILL};
use super::*;
use crate::Project;

/// Add a shape with its middle and size, turned by degrees.
fn put(project: &mut Project, shape: Shape, role: Role, [at, size, turn]: [Vec3; 3]) -> ObjectId {
    let mut object = Object::new(shape, "Thing", Color::WHITE).at(at);
    object.scale = Track::new(size);
    object.rotation = Track::new(turn);
    object.role = role;
    project.add(object).unwrap()
}

fn crate_at(project: &mut Project, at: Vec3, size: f32) -> ObjectId {
    let place = [at, Vec3::splat(size), Vec3::ZERO];
    put(project, Shape::Cube, Role::Loose, place)
}

fn at(play: &Play, id: ObjectId) -> Vec3 {
    let bodies = play.bodies.as_ref().unwrap();
    bodies.loose[bodies.goes[&id]].now.at
}

fn rests(play: &Play, id: ObjectId) -> bool {
    let bodies = play.bodies.as_ref().unwrap();
    bodies.world.bodies[bodies.body(id).unwrap()].is_sleeping()
}

/// Have an object be somewhere else on frame 120, on the way there until then.
fn moves(project: &mut Project, id: ObjectId, to: Vec3) {
    let property = Property::Position;
    project.edit(Edit::AddKey(id, property, 0)).unwrap();
    let set = Edit::Set {
        id,
        property,
        frame: 120,
        value: to,
    };
    project.edit(set).unwrap();
}

#[test]
fn a_stack_stands_and_comes_to_rest() {
    let mut project = stage(&[]);
    let ids: Vec<ObjectId> = (0..5)
        .map(|i| {
            crate_at(
                &mut project,
                Vec3::new(3.0, 0.25 + i as f32 * 0.5, 0.0),
                0.5,
            )
        })
        .collect();
    let before = project.document().clone();
    let mut play = play(&project);
    go(&mut play, 10.0, STILL);
    for (i, id) in ids.iter().enumerate() {
        let want = Vec3::new(3.0, 0.25 + i as f32 * 0.5, 0.0);
        let at = at(&play, *id);
        assert!(at.distance(want) < 0.03, "{i}: {at}");
        assert!(rests(&play, *id));
        let shown = play.stage.placed(*id, 0.0).unwrap().cube.position;
        assert!(shown.distance(at) < 1e-3);
    }
    assert!(*project.document() == before, "the project stays as it is");
}

#[test]
fn without_anything_loose_there_is_nothing_to_work_out() {
    let project = stage(&[(Vec3::X * 3.0, Vec3::ONE)]);
    assert!(play(&project).bodies.is_none());
    // The player isn't loose, whatever it is.
    let mut project = stage(&[]);
    let id = project.document().objects()[0].id();
    project.edit(Edit::SetRole(id, Role::Loose)).unwrap();
    assert!(play(&project).bodies.is_none());
}

#[test]
fn every_shape_lands_on_the_floor_and_stays() {
    let sizes = [
        Vec3::ONE,
        Vec3::new(1.4, 0.6, 0.8),
        Vec3::new(0.3, 1.2, 0.7),
    ];
    let mut project = stage(&[]);
    let mut ids = Vec::new();
    let all = Shape::ALL.into_iter().chain(made());
    for (i, shape) in all.enumerate() {
        for (j, size) in sizes.into_iter().enumerate() {
            let at = Vec3::new(4.0 + i as f32 * 3.0, 2.0, j as f32 * 3.0);
            let place = [at, size, Vec3::new(20.0, 30.0, 40.0)];
            ids.push(put(&mut project, shape.clone(), Role::Loose, place));
        }
    }
    let mut play = play(&project);
    go(&mut play, 12.0, STILL);
    for solid in play.bodies.as_ref().unwrap().solids() {
        let low = solid.nearest(solid.at.with_y(-50.0));
        assert!(low.y.abs() < 0.03, "{low} {solid:?}");
        let body = &play.bodies.as_ref().unwrap();
        let body = &body.world.bodies[body.body(solid.id).unwrap()];
        assert!(
            rests(&play, solid.id),
            "{} {} {solid:?}",
            body.linvel(),
            body.angvel()
        );
        let start = project.document().placed(solid.id, 0.0).unwrap().joint;
        assert!(solid.at.distance(start) < 4.0, "{solid:?}");
    }
    assert_eq!(play.bodies.as_ref().unwrap().solids().len(), ids.len());
}

#[test]
fn a_ball_rolls_down_a_slope() {
    let mut project = stage(&[]);
    let slope = [
        Vec3::new(6.0, 0.5, 0.0),
        Vec3::new(6.0, 0.2, 3.0),
        Vec3::Z * -15.0,
    ];
    put(&mut project, Shape::Cube, Role::Solid, slope);
    let ball = [Vec3::new(4.5, 1.6, 0.0), Vec3::splat(0.6), Vec3::ZERO];
    let ball = put(&mut project, Shape::Sphere, Role::Loose, ball);
    let mut play = play(&project);
    go(&mut play, 3.0, STILL);
    let went = at(&play, ball);
    assert!(went.x > 8.0 && went.z.abs() < 0.2, "{went}");
    assert!((went.y - 0.3).abs() < 0.02);
    let turned = play.bodies.as_ref().unwrap().loose[0].now.turn;
    assert!(turned.angle_between(Quat::IDENTITY) > 0.1, "it rolls");
}

#[test]
fn the_player_pushes_and_heavy_things_slow_it_down() {
    let went = |size: f32, stacked: usize| {
        let mut project = stage(&[]);
        let ids: Vec<ObjectId> = (0..stacked)
            .map(|i| {
                let up = size * (0.5 + i as f32);
                crate_at(&mut project, Vec3::new(0.0, up, 2.0), size)
            })
            .collect();
        let mut play = play(&project);
        go(&mut play, 4.0, AHEAD);
        let into = play.feet().z + 0.5 - (at(&play, ids[0]).z - size * 0.5);
        assert!(
            play.feet().y < 0.01 && into < 0.05,
            "{} {into}",
            play.feet()
        );
        play.feet().z
    };
    let free = 4.0 * WALK - 0.1;
    let [light, same, two] = [went(0.6, 1), went(1.4, 1), went(1.4, 2)];
    assert!(light > 2.5 && light < free, "{light}");
    assert!(same < light - 0.2 && same > 1.6, "{same} {light}");
    assert!(two < same - 0.2, "{two} {same}");
}

#[test]
fn a_crate_pushed_off_an_edge_falls() {
    let high = (Vec3::new(0.0, 0.5, 1.5), Vec3::new(4.0, 1.0, 5.0));
    let mut project = stage(&[high]);
    let id = crate_at(&mut project, Vec3::new(0.0, 1.3, 2.5), 0.6);
    let mut play = play(&project);
    go(&mut play, 1.0, AHEAD);
    assert!((at(&play, id).y - 1.3).abs() < 0.02);
    go(&mut play, 4.0, Controls { run: true, ..AHEAD });
    go(&mut play, 2.0, STILL);
    let at = at(&play, id);
    assert!(at.z > 4.0 && (at.y - 0.3).abs() < 0.03, "{at}");
}

#[test]
fn nothing_gets_pushed_through_a_wall() {
    for (thick, run) in [(0.4, false), (0.4, true), (0.02, false), (0.02, true)] {
        let wall = (Vec3::new(0.0, 2.0, 3.0), Vec3::new(20.0, 4.0, thick));
        let mut project = stage(&[wall]);
        let low = crate_at(&mut project, Vec3::new(0.0, 0.3, 1.5), 0.6);
        let ball = [Vec3::new(0.3, 0.9, 1.5), Vec3::splat(0.5), Vec3::ZERO];
        let ball = put(&mut project, Shape::Sphere, Role::Loose, ball);
        let mut play = play(&project);
        for _ in 0..360 {
            go(&mut play, 1.0 / 60.0, Controls { run, ..AHEAD });
            for id in [low, ball] {
                assert!(at(&play, id).z < 3.0, "{thick} {run} {}", at(&play, id));
            }
            assert!(play.feet().z < 3.0 - 0.4, "{}", play.feet());
        }
    }
}

#[test]
fn what_is_fast_doesnt_get_through_something_thin() {
    let mut project = stage(&[(Vec3::new(0.0, 2.0, 6.0), Vec3::new(20.0, 4.0, 0.01))]);
    let table = [
        Vec3::new(5.0, 1.0, 0.0),
        Vec3::new(2.0, 1.0, 2.0),
        Vec3::ZERO,
    ];
    put(&mut project, Shape::Plane, Role::Solid, table);
    let shot = crate_at(&mut project, Vec3::new(3.0, 1.0, 2.0), 0.1);
    let falls = crate_at(&mut project, Vec3::new(5.0, 40.0, 0.0), 0.1);
    let mut play = play(&project);
    let bodies = play.bodies.as_mut().unwrap();
    let body = bodies.body(shot).unwrap();
    bodies.world.bodies[body].set_linvel(Vector::Z * 24.0, true);
    for _ in 0..360 {
        go(&mut play, 1.0 / 60.0, STILL);
        assert!(at(&play, shot).z < 6.0, "{}", at(&play, shot));
        assert!(at(&play, falls).y > 1.0, "{}", at(&play, falls));
    }
}

#[test]
fn a_platform_carries_what_is_on_it_and_starting_over_throws_nothing() {
    let mut project = stage(&[(Vec3::new(5.0, 0.1, 0.0), Vec3::new(2.0, 0.2, 2.0))]);
    let platform = project.document().objects()[1].id();
    moves(&mut project, platform, Vec3::new(8.0, 1.1, 0.0));
    let ids: Vec<ObjectId> = (0..3)
        .map(|i| {
            crate_at(
                &mut project,
                Vec3::new(5.0, 0.45 + i as f32 * 0.5, 0.0),
                0.5,
            )
        })
        .collect();
    // One in the way of where it starts again.
    let ball = [Vec3::new(5.0, 0.3, 3.0), Vec3::splat(0.6), Vec3::ZERO];
    let ball = put(&mut project, Shape::Sphere, Role::Loose, ball);
    let mut play = play(&project);
    go(&mut play, 3.9, STILL);
    for (i, id) in ids.iter().enumerate() {
        let want = Vec3::new(8.0, 1.45 + i as f32 * 0.5, 0.0);
        let at = at(&play, *id);
        assert!(at.distance(want) < 0.25, "{i}: {at}");
    }
    // Its place is taken when it is back.
    let bodies = play.bodies.as_mut().unwrap();
    let body = bodies.body(ball).unwrap();
    bodies.world.bodies[body].set_position(spot(Vec3::new(5.0, 0.3, 0.0), Quat::IDENTITY), true);
    for _ in 0..600 {
        go(&mut play, 1.0 / 60.0, STILL);
        let bodies = play.bodies.as_ref().unwrap();
        for loose in &bodies.loose {
            let speed = vec3(bodies.world.bodies[loose.body].linvel()).length();
            assert!(speed < 7.0, "{speed}");
            assert!(loose.now.at.length() < 14.0, "{}", loose.now.at);
        }
    }
}

#[test]
fn standing_on_crates_and_jumping_on_them_is_steady() {
    let mut project = stage(&[]);
    crate_at(&mut project, Vec3::new(0.0, 0.4, 0.0), 0.8);
    let top = crate_at(&mut project, Vec3::new(0.0, 1.2, 0.0), 0.8);
    let mut play = play(&project);
    assert!((play.feet().y - 1.6).abs() < 0.02, "{}", play.feet());
    go(&mut play, 1.0, STILL);
    let stood = play.feet();
    for _ in 0..300 {
        go(&mut play, 1.0 / 60.0, STILL);
        assert!(play.is_on_ground());
        assert!(
            play.feet().distance(stood) < 0.005,
            "{} {stood}",
            play.feet()
        );
    }
    for _ in 0..5 {
        go(
            &mut play,
            1.0 / 60.0,
            Controls {
                go: Vec2::ZERO,
                ..LEAP
            },
        );
        let mut most = 0.0f32;
        for _ in 0..90 {
            go(&mut play, 1.0 / 60.0, STILL);
            most = most.max(play.feet().y);
        }
        assert!((most - 1.6 - HOP).abs() < 0.08, "{most}");
        assert!((play.feet().y - 1.6).abs() < 0.03, "{}", play.feet());
    }
    assert!(at(&play, top).with_y(0.0).length() < 0.1);
}

#[test]
fn things_fall_on_the_player_and_not_through() {
    let mut project = stage(&[]);
    let id = crate_at(&mut project, Vec3::new(0.1, 5.0, 0.0), 0.5);
    let mut play = play(&project);
    for _ in 0..240 {
        go(&mut play, 1.0 / 60.0, STILL);
        let rod = play.feet() + Vec3::Y * 0.5;
        let near = play.bodies.as_ref().unwrap().solids()[0].nearest(rod);
        assert!(near.distance(rod) > 0.35, "{near} {rod}");
        assert!(play.feet().with_y(0.0).length() < 1.5 && play.feet().y < 0.3);
    }
    assert!(at(&play, id).y < 0.6);
}

#[test]
fn how_often_it_is_drawn_makes_no_difference_to_what_tumbles() {
    let ends = |fps: u32| {
        let mut project = stage(&[]);
        let ids: Vec<ObjectId> = (0..6)
            .map(|i| {
                let [x, y] = [i % 2, i / 2].map(|n| n as f32);
                crate_at(
                    &mut project,
                    Vec3::new(x * 0.52 - 0.2, 0.25 + y * 0.5, 2.0),
                    0.5,
                )
            })
            .collect();
        let mut play = play(&project);
        let camera = play.ways()[0];
        for _ in 0..fps * 3 {
            // The camera comes round by the frame, so look the same way.
            play.camera.yaw = camera.x.atan2(camera.z) + std::f32::consts::PI;
            play.step(Duration::from_secs_f64(1.0 / f64::from(fps)), AHEAD);
        }
        let all: Vec<Vec3> = ids.iter().map(|id| at(&play, *id)).collect();
        (play.feet(), all)
    };
    let (feet, all) = ends(60);
    assert!(all.iter().any(|at| at.z > 3.0), "{all:?}");
    for fps in [24, 40, 144] {
        let (other, others) = ends(fps);
        // Up to one step more or less has been taken.
        assert!(feet.distance(other) < 0.03, "{fps}: {feet} {other}");
        for (a, b) in all.iter().zip(&others) {
            assert!(a.distance(*b) < 0.05, "{fps}: {a} {b}");
        }
    }
}

#[test]
fn what_starts_inside_something_comes_out_gently() {
    let mut project = stage(&[(Vec3::new(4.0, 1.0, 0.0), Vec3::splat(2.0))]);
    for i in 0..8 {
        let at = Vec3::new(3.5 + i as f32 * 0.1, 0.2 * i as f32 + 0.1, 0.1 * i as f32);
        crate_at(&mut project, at, 0.7);
    }
    let mut play = play(&project);
    for _ in 0..600 {
        go(&mut play, 1.0 / 60.0, STILL);
        for loose in &play.bodies.as_ref().unwrap().loose {
            let at = loose.now.at;
            assert!(at.distance(Vec3::X * 4.0) < 7.0 && at.y > -1.0, "{at}");
        }
    }
    for loose in &play.bodies.as_ref().unwrap().loose {
        assert!(loose.now.at.y > 0.3, "{}", loose.now.at);
    }
}

#[test]
fn what_is_attached_goes_along_as_one() {
    let mut project = stage(&[]);
    let id = crate_at(&mut project, Vec3::new(4.0, 2.0, 0.0), 0.5);
    let arm = [
        Vec3::new(5.0, 2.0, 0.0),
        Vec3::new(1.5, 0.2, 0.2),
        Vec3::ZERO,
    ];
    let arm = put(&mut project, Shape::Cube, Role::Solid, arm);
    let coin = [Vec3::new(4.0, 2.5, 0.0), Vec3::splat(0.2), Vec3::ZERO];
    let coin = put(&mut project, Shape::Sphere, Role::Coin, coin);
    for part in [arm, coin] {
        let to = Some(id);
        let edit = Edit::Attach {
            id: part,
            to,
            frame: 0,
        };
        project.edit(edit).unwrap();
    }
    // What the timeline does with it is only for its start.
    moves(&mut project, id, Vec3::new(4.0, 9.0, 0.0));
    let mut play = play(&project);
    assert_eq!(play.bodies.as_ref().unwrap().loose.len(), 1);
    go(&mut play, 3.0, STILL);
    let place = |document: &Document, id| {
        let cube = document.placed(id, 0.0).unwrap().cube;
        (cube.position, cube.rotation)
    };
    let (was, now) = (project.document(), &play.stage);
    assert!(place(now, id).0.y < 0.5);
    for part in [arm, coin] {
        let [a, b] = [was, now].map(|d| place(d, id).0.distance(place(d, part).0));
        assert!((a - b).abs() < 1e-3, "{a} {b}");
    }
    // Its long arm is as solid as the rest.
    let low = play.bodies.as_ref().unwrap().solids().iter().map(|s| {
        let low = s.nearest(s.at.with_y(-50.0));
        low.y
    });
    assert!(low.fold(f32::INFINITY, f32::min) > -0.02);
}

#[test]
fn a_door_that_is_gone_lets_things_through() {
    let mut project = stage(&[]);
    let door = [
        Vec3::new(4.0, 1.0, 0.0),
        Vec3::new(2.0, 0.2, 2.0),
        Vec3::ZERO,
    ];
    let door = put(&mut project, Shape::Cube, Role::Door, door);
    let id = crate_at(&mut project, Vec3::new(4.0, 1.4, 0.0), 0.5);
    let mut play = play(&project);
    go(&mut play, 4.0, STILL);
    assert!((at(&play, id).y - 1.35).abs() < 0.02 && rests(&play, id));
    play.stage.find(door).unwrap().role = Role::Scenery;
    go(&mut play, 2.0, STILL);
    assert!((at(&play, id).y - 0.25).abs() < 0.02, "{}", at(&play, id));
}

#[test]
fn a_platform_that_starts_to_move_wakes_what_sleeps_on_it() {
    let mut project = stage(&[(Vec3::new(5.0, 0.1, 0.0), Vec3::new(2.0, 0.2, 2.0))]);
    let platform = project.document().objects()[1].id();
    let id = crate_at(&mut project, Vec3::new(5.0, 0.45, 0.0), 0.5);
    let mut play = play(&project);
    go(&mut play, 4.0, STILL);
    assert!(rests(&play, id));
    for i in 0..240 {
        let object = play.stage.find(platform).unwrap();
        object.position = Track::new(Vec3::new(5.0 + i as f32 / 240.0, 0.1, 0.0));
        play.step(Duration::from_secs_f32(STEP), STILL);
    }
    assert!((at(&play, id).x - 6.0).abs() < 0.1, "{}", at(&play, id));
}

/// Where every bone is.
fn joints(play: &Play) -> Vec<Vec3> {
    let places = play.stage.places(0.0);
    let bones = play.stage.characters[0].bones.iter();
    bones.map(|id| places[id].at).collect()
}

/// How much further apart a bone and the one it is on are than they were.
fn stretched(play: &Play, was: &[Vec3]) -> f32 {
    let now = joints(play);
    let bones = &play.stage.characters[0].model.bones;
    let long = |at: &[Vec3], bone: usize, on: usize| at[bone].distance(at[on]);
    let pairs = bones.iter().enumerate();
    let pairs = pairs.filter_map(|(bone, b)| Some((bone, b.parent?)));
    pairs
        .map(|(bone, on)| (long(&now, bone, on) - long(was, bone, on)).abs())
        .fold(0.0, f32::max)
}

#[test]
fn a_person_falls_limp_in_one_piece_and_gets_up_again() {
    for speed in [0.0, 1.0] {
        let project = character("Rig|Walk");
        let mut play = play(&project);
        let ahead = Controls {
            go: Vec2::Y * speed,
            run: true,
            ..STILL
        };
        go(&mut play, 1.0, ahead);
        let was = joints(&play);
        let start = play.feet();
        play.collapse();
        assert!(play.is_limp());
        // Where it was is where it starts to fall.
        let begun = joints(&play);
        assert!(was.iter().zip(&begun).all(|(a, b)| a.distance(*b) < 1e-3));
        assert!(
            play.bodies.as_ref().unwrap().walkers[0]
                .limp
                .as_ref()
                .unwrap()
                .parts
                .len()
                >= 9
        );
        for _ in 0..240 {
            go(&mut play, 1.0 / 60.0, AHEAD);
            let off = stretched(&play, &was);
            assert!(off < 1e-3, "{off}");
            for joint in joints(&play) {
                assert!(joint.y > -0.03 && joint.distance(start) < 5.0, "{joint}");
            }
        }
        let lies = joints(&play);
        let high = lies.iter().map(|at| at.y).fold(0.0, f32::max);
        assert!(
            high < play.heroes[0].tall * 0.4,
            "it lies: {high} of {}",
            play.heroes[0].tall
        );
        go(&mut play, 1.0, AHEAD);
        let rests = joints(&play);
        let moves = lies.iter().zip(&rests).map(|(a, b)| a.distance(*b));
        let moves = moves.fold(0.0, f32::max);
        assert!(moves < 0.05, "the controls do nothing: {moves}");
        assert!(play.feet().distance(rests[0]) < play.heroes[0].tall * 0.3);

        // It gets up from how it lies, where it lies.
        let feet = play.feet();
        play.recover();
        assert!(!play.is_limp() && play.bodies.is_none());
        let begun = joints(&play);
        let jumps = rests.iter().zip(&begun).map(|(a, b)| a.distance(*b));
        assert!(jumps.fold(0.0, f32::max) < 0.02);
        go(&mut play, 1.0, STILL);
        assert!(play.feet().distance(feet) < 0.05 && play.is_on_ground());
        let up = joints(&play).iter().map(|at| at.y).fold(0.0, f32::max);
        let stood = was.iter().map(|at| at.y).fold(0.0, f32::max);
        assert!((up - stood).abs() < 0.1, "{up} {stood}");
        go(&mut play, 1.0, AHEAD);
        assert!(play.feet().distance(feet) > 0.5);
    }
}

#[test]
fn knees_and_elbows_dont_fold_back() {
    let project = character("Rig|Walk");
    for turn in 0..6 {
        let mut play = play(&project);
        go(&mut play, 0.2 * turn as f32, AHEAD);
        play.heroes[0].speed = Quat::from_rotation_y(turn as f32) * Vec3::new(0.0, 2.0, 4.0);
        play.collapse();
        for _ in 0..180 {
            go(&mut play, 1.0 / 60.0, STILL);
            let bodies = play.bodies.as_ref().unwrap();
            for (_, joint) in bodies.world.impulse_joints.iter() {
                let [a, b] = [joint.body1(), joint.body2()].map(|b| &bodies.world.bodies[b]);
                let [a, b] = [
                    *a.position() * joint.data.local_frame1,
                    *b.position() * joint.data.local_frame2,
                ];
                let turn = place(&a).turn.inverse() * place(&b).turn;
                let is_hinge = joint.data.locked_axes.bits().count_ones() == 5;
                let (axis, angle) = turn.to_axis_angle();
                let angle = wrap(angle * axis.x);
                if is_hinge {
                    assert!((-0.35..2.6).contains(&angle), "{angle}");
                }
            }
        }
    }
}

#[test]
fn it_gets_up_where_it_is_put() {
    let project = character("Rig|Walk");
    let mut play = play(&project);
    play.collapse();
    go(&mut play, 1.0, STILL);
    let there = Vec3::new(20.0, 0.0, -7.0);
    play.heroes[0].feet = there;
    play.recover();
    go(&mut play, 1.0, STILL);
    assert!(play.feet().distance(there) < 0.05, "{}", play.feet());
    for joint in joints(&play) {
        assert!((joint - there).with_y(0.0).length() < play.heroes[0].tall);
    }
    // Neither does anything twice.
    play.recover();
    assert!(!play.is_limp());
}

#[test]
fn what_isnt_a_person_tumbles_whole() {
    let mut project = stage(&[(Vec3::new(0.0, 1.0, 2.0), Vec3::new(6.0, 2.0, 0.05))]);
    let hero = project.document().objects()[0].id();
    let hat = [Vec3::new(0.0, 1.2, 0.0), Vec3::splat(0.4), Vec3::ZERO];
    let hat = put(&mut project, Shape::Cube, Role::Solid, hat);
    let attach = Edit::Attach {
        id: hat,
        to: Some(hero),
        frame: 0,
    };
    project.edit(attach).unwrap();
    let mut play = play(&project);
    go(&mut play, 0.5, AHEAD);
    play.heroes[0].speed = Vec3::new(1.0, 3.0, 9.0);
    play.collapse();
    for _ in 0..240 {
        go(&mut play, 1.0 / 60.0, STILL);
        let at = play.stage.placed(hero, 0.0).unwrap().cube.position;
        assert!(at.z < 2.0 && at.y > 0.4, "{at}");
    }
    let turn = play.stage.placed(hero, 0.0).unwrap().cube.rotation;
    assert!(turn.angle_between(Quat::IDENTITY) > 0.5, "it fell over");
    play.recover();
    go(&mut play, 1.0, STILL);
    let place = play.stage.placed(hero, 0.0).unwrap().cube;
    assert!((place.rotation * Vec3::Y).y > 0.999);
    assert!((place.position.y - 0.5).abs() < 0.01);
}

#[test]
fn a_limp_person_falls_onto_loose_things() {
    let mut project = character("Rig|Walk");
    let crates = (0..4).map(|i| Vec3::new(i as f32 * 0.45 - 0.7, 0.2, 1.2));
    let ids: Vec<ObjectId> = crates.map(|at| crate_at(&mut project, at, 0.4)).collect();
    let mut play = play(&project);
    play.heroes[0].speed = Vec3::Z * 4.0;
    play.collapse();
    go(&mut play, 3.0, STILL);
    assert!(
        ids.iter().any(|id| at(&play, *id).z > 1.3),
        "it pushes them"
    );
    play.recover();
    assert!(play.bodies.is_some(), "the crates are still loose");
    go(&mut play, 1.0, STILL);
    assert!(play.is_on_ground());
}

#[test]
fn who_is_thrown_goes_head_over_heels() {
    let project = character("Rig|Walk");
    let mut play = play(&project);
    play.heroes[0].speed = Vec3::new(0.0, 1.9, -2.2) * play.heroes[0].tall;
    play.collapse();
    let head = |play: &Play| {
        let up = joints(play).into_iter().max_by(|a, b| a.y.total_cmp(&b.y));
        up.unwrap() - joints(play)[0]
    };
    let was = head(&play);
    let top = joints(&play)
        .iter()
        .position(|at| (*at - joints(&play)[0] - was).length() < 1e-4)
        .unwrap();
    let mut least = f32::INFINITY;
    for _ in 0..60 {
        go(&mut play, 1.0 / 60.0, STILL);
        let now = joints(&play);
        least = least.min((now[top] - now[0]).normalize().y);
    }
    assert!(least < -0.3, "its head was below its hips: {least}");
}
