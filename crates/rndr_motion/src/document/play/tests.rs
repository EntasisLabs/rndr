use super::*;
use crate::form::{Corner, Make, Sketch};
use crate::person;
use crate::Project;

pub(super) const AHEAD: Controls = Controls {
    go: Vec2::Y,
    run: false,
    jump: false,
    punch: false,
    block: false,
};
pub(super) const LEAP: Controls = Controls {
    jump: true,
    ..AHEAD
};
pub(super) const STILL: Controls = Controls {
    go: Vec2::ZERO,
    ..AHEAD
};

/// A hero one unit high at the start, and boxes with their middle and size.
pub(super) fn stage(boxes: &[(Vec3, Vec3)]) -> Project {
    let mut project = Project::default();
    project.add(Object::cube("Hero", Color::WHITE)).unwrap();
    for (at, size) in boxes {
        let mut object = Object::cube("Box", Color::WHITE).at(*at);
        object.scale = Track::new(*size);
        project.add(object).unwrap();
    }
    project
}

pub(super) fn play(project: &Project) -> Play {
    Play::new(project.document(), None, 0.0).unwrap()
}

pub(super) fn go(play: &mut Play, seconds: f32, controls: Controls) {
    for _ in 0..(seconds * 60.0).round() as u32 {
        play.step(Duration::from_secs_f32(1.0 / 60.0), controls);
    }
}

/// Go to a place over the floor, whichever way the camera looks.
pub(super) fn head(play: &mut Play, to: Vec3, seconds: f32, run: bool) {
    for _ in 0..(seconds * 60.0) as u32 {
        let way = (to - play.feet()).with_y(0.0).normalize_or_zero();
        let [ahead, right] = play.ways();
        let go = Vec2::new(way.dot(right), way.dot(ahead));
        let controls = Controls { go, run, ..STILL };
        play.step(Duration::from_secs_f32(1.0 / 60.0), controls);
    }
}

/// A thick L with a hole through it, and half a cup spun round.
pub(super) fn made() -> [Shape; 2] {
    let corners = |all: &[[f32; 2]]| all.iter().map(|at| Corner::sharp(*at)).collect();
    let bent = [
        [0.0, 0.0],
        [2.0, 0.0],
        [2.0, 1.0],
        [1.0, 1.0],
        [1.0, 2.0],
        [0.0, 2.0],
    ];
    let cup = [
        [0.0, 0.0],
        [0.6, 0.0],
        [1.0, 1.5],
        [0.8, 1.5],
        [0.4, 0.2],
        [0.0, 0.2],
    ];
    let of = |outline: &[[f32; 2]], make| Sketch {
        outline: corners(outline),
        holes: Vec::new(),
        make,
        thick: 0.8,
        soft: 0.3,
    };
    let mut holed = of(&bent, Make::Standing);
    let hole = [[0.3, 0.3], [0.7, 0.3], [0.7, 0.7], [0.3, 0.7]];
    holed.holes = vec![hole.map(Corner::round).into()];
    [holed, of(&cup, Make::Spun)].map(|sketch| Shape::Made(Arc::new(Form::new(sketch).unwrap())))
}

pub(super) fn character(clip: &str) -> Project {
    read(person::glb(), clip)
}

fn read(mut file: Vec<u8>, clip: &str) -> Project {
    let from = b"Rig|Wave";
    let at = file.windows(from.len()).position(|w| w == from).unwrap();
    file[at..at + from.len()].copy_from_slice(clip.as_bytes());
    let model = Arc::new(Model::read(file).unwrap());
    let mut project = Project::default();
    project.add_model(model, "Ann", Vec3::ZERO).unwrap();
    project
}

#[test]
fn it_goes_where_the_camera_looks_and_stops_when_let_go() {
    let project = stage(&[]);
    let mut play = play(&project);
    let ahead = play.ways()[0];
    go(&mut play, 2.0, AHEAD);
    let went = play.feet();
    assert!(went.normalize().dot(ahead) > 0.999 && play.is_on_ground());
    assert!((went.length() - 2.0 * WALK).abs() < 0.2, "{went}");
    go(&mut play, 1.0, STILL);
    let stopped = play.feet();
    go(&mut play, 1.0, STILL);
    assert_eq!(play.feet(), stopped);
    // To the right it turns to face that way.
    let right = play.ways()[1];
    let to_right = Controls {
        go: Vec2::X,
        ..STILL
    };
    go(&mut play, 0.5, to_right);
    let faces = Quat::from_rotation_y(play.heroes[0].facing) * Vec3::Z;
    assert!(faces.dot(right) > 0.9, "{faces}");
    assert_eq!(project.document().objects()[0].position.at(0.0).z, 0.0);
}

#[test]
fn how_often_it_is_drawn_makes_no_difference() {
    let project = stage(&[]);
    let went = |frames: u32| {
        let mut play = play(&project);
        for frame in 0..frames {
            let controls = if frame == 0 { LEAP } else { AHEAD };
            play.step(Duration::from_secs_f32(0.4 / frames as f32), controls);
        }
        play.feet()
    };
    let (slow, fast) = (went(6), went(48));
    assert!(slow.distance(fast) < 0.05, "{slow} {fast}");
}

#[test]
fn nothing_gets_through_a_wall_however_thin_or_fast() {
    let wall = (Vec3::new(0.0, 2.0, 3.0), Vec3::new(20.0, 4.0, 0.02));
    let project = stage(&[wall]);
    let mut play = play(&project);
    for _ in 0..40 {
        let controls = Controls { run: true, ..LEAP };
        play.step(Duration::from_millis(100), controls);
        assert!(play.feet().z <= 3.0 - 0.5 + 0.01, "{}", play.feet());
    }
    assert!(play.feet().z > 2.4);
    // Along it, it goes on.
    let x = play.feet().x;
    head(&mut play, Vec3::new(30.0, 0.0, 30.0), 2.0, false);
    assert!(play.feet().x > x + 0.8 && play.feet().z <= 2.51);
}

#[test]
fn every_shape_is_solid_from_every_side() {
    let mut worst = (f32::INFINITY, String::new());
    // What falls into a cup can be too wide for it, as between two walls.
    let [holed, _] = made();
    for shape in Shape::ALL.into_iter().chain([holed]) {
        for turn in 0..12 {
            let mut project = stage(&[]);
            let turn = turn as f32;
            let mut thing =
                Object::new(shape.clone(), "Thing", Color::WHITE).at(Vec3::new(0.0, 0.6, 4.0));
            thing.rotation = Track::new(Vec3::new(turn * 31.0, turn * 47.0, turn * 13.0));
            thing.scale = Track::new(Vec3::new(1.5, 1.0, 2.5));
            project.add(thing).unwrap();
            let id = project.document().objects()[1].id();
            let cube = project.document().placed(id, 0.0).unwrap().cube;
            let mut play = play(&project);
            head(&mut play, Vec3::Z * 9.0, 6.0, true);
            // Places all over it, some of them inside.
            let solid = Solid::new(id, &cube);
            let model = cube.model();
            for i in 0..1000 {
                let at = [i % 10, i / 10 % 10, i / 100].map(|n| n as f32 / 9.0 - 0.5);
                let at = model.transform_point3(Vec3::from(at));
                let on = solid.nearest(at);
                let again = solid.nearest(on);
                assert!(again.distance(on) < 1e-3, "{on} {again} {solid:?}");
                let rod = play.feet() + Vec3::Y * 0.5;
                if rod.distance(on) < worst.0 {
                    worst = (rod.distance(on), format!("{turn} {rod} {on} {shape:?}"));
                }
            }
        }
    }
    assert!(worst.0 > 0.5 - 0.02, "{worst:?}");
}

#[test]
fn it_jumps_onto_what_is_low_enough() {
    for (high, reaches) in [(0.5, true), (1.0, true), (1.5, false)] {
        let step = (Vec3::new(0.0, high / 2.0, 3.0), Vec3::new(4.0, high, 3.0));
        let project = stage(&[step]);
        let mut play = play(&project);
        go(&mut play, 1.5, AHEAD);
        go(&mut play, 0.02, LEAP);
        assert!(!play.is_on_ground());
        go(&mut play, 1.0, AHEAD);
        let y = play.feet().y;
        assert_eq!((y - high).abs() < 0.01, reaches, "{high}: {y}");
        assert!(play.is_on_ground());
        // And then falls off the far side.
        if reaches {
            go(&mut play, 5.0, AHEAD);
            assert!(play.feet().y == 0.0 && play.feet().z > 4.5);
        }
    }
}

#[test]
fn a_jump_is_as_high_as_it_says_and_isnt_missed() {
    let project = stage(&[]);
    let mut play = play(&project);
    let mut top = 0.0f32;
    let mut jumps = 0;
    for frame in 0..120 {
        // The second is asked for just before it lands.
        let near = play.heroes[0].speed.y < 0.0 && play.feet().y < 0.15 && jumps < 2;
        let jump = frame == 0 || near;
        let was = play.heroes[0].speed.y;
        play.step(Duration::from_millis(16), Controls { jump, ..STILL });
        jumps += u32::from(play.heroes[0].speed.y > was + 1.0 && play.heroes[0].speed.y > 0.0);
        top = top.max(play.feet().y);
    }
    assert!((top - HOP).abs() < 0.03, "{top}");
    assert_eq!(jumps, 2);
    assert!(play.is_on_ground());
}

#[test]
fn slopes_and_stairs_are_walked_down_without_falling() {
    let mut project = stage(&[]);
    let mut slope = Object::cube("Slope", Color::WHITE).at(Vec3::new(0.0, 0.0, 6.0));
    slope.scale = Track::new(Vec3::new(4.0, 0.4, 8.0));
    slope.rotation = Track::new(Vec3::X * -25.0);
    project.add(slope).unwrap();
    let mut play = play(&project);
    let mut top = 0.0f32;
    for way in [9.0, 0.0] {
        for _ in 0..320 {
            head(&mut play, Vec3::Z * way, 1.0 / 30.0, false);
            top = top.max(play.feet().y);
            assert!(play.is_on_ground(), "{}", play.feet());
        }
    }
    assert!(top > 0.6, "{top}");
    // Standing on it, it stays there.
    head(&mut play, Vec3::Z * 9.0, 8.0, false);
    go(&mut play, 0.5, STILL);
    let stood = play.feet();
    go(&mut play, 2.0, STILL);
    assert!(stood.y > 0.1 && play.feet().distance(stood) < 1e-3);
}

#[test]
fn what_it_stands_on_takes_it_along() {
    let mut project = stage(&[(Vec3::new(0.0, 0.1, 0.0), Vec3::new(3.0, 0.2, 3.0))]);
    let id = project.document().objects()[1].id();
    let position = Property::Position;
    project.edit(Edit::AddKey(id, position, 0)).unwrap();
    let value = Vec3::new(4.0, 2.1, 0.0);
    let set = Edit::Set {
        id,
        property: position,
        frame: 120,
        value,
    };
    project.edit(set).unwrap();
    let mut play = play(&project);
    assert!((play.feet().y - 0.2).abs() < 0.01, "it starts on top");
    let start = play.feet();
    go(&mut play, 3.9, STILL);
    let went = play.feet() - start;
    assert!(went.distance(Vec3::new(4.0, 2.0, 0.0)) < 0.1, "{went}");
    // Then the platform is back at once, and leaves it behind.
    go(&mut play, 1.0, STILL);
    assert!(play.feet().y < 0.5 && play.feet().x > 3.5);
}

#[test]
fn it_gets_out_of_what_appears_around_it() {
    let project = stage(&[(Vec3::new(0.2, 1.0, 0.1), Vec3::splat(2.0))]);
    let mut play = play(&project);
    go(&mut play, 1.0, STILL);
    assert!((play.feet().y - 2.0).abs() < 0.01, "{}", play.feet());
}

#[test]
fn the_camera_stays_on_this_side_of_a_wall() {
    let wall = (Vec3::new(0.0, 2.0, -1.0), Vec3::new(20.0, 4.0, 0.2));
    let project = stage(&[wall]);
    let mut play = play(&project);
    let eye = |play: &Play| play.scene().camera.eye();
    assert!(eye(&play).z > -0.9, "{}", eye(&play));
    head(&mut play, Vec3::Z * 9.0, 5.0, false);
    let far = eye(&play).distance(play.feet());
    assert!(far > 2.0, "{far}");
    play.look(0.0, -9.0);
    go(&mut play, 1.0, STILL);
    assert!(eye(&play).y > 0.05, "{}", eye(&play));
}

#[test]
fn a_character_walks_as_fast_as_its_animation_does() {
    let project = character("Rig|Walk");
    let mut play = play(&project);
    assert_eq!(play.missing(), ["idle", "run", "jump"]);
    let [walk, run] = play.paces(0);
    // It goes a metre in a second, on the spot here.
    assert!((walk - 1.0).abs() < 0.03 && (run - walk * 1.8).abs() < 1e-3);
    let hips = |play: &Play| play.stage.placed(play.player(), 0.0).unwrap().joint;
    for _ in 0..180 {
        play.step(Duration::from_millis(16), AHEAD);
        let off = (hips(&play) - play.feet()).with_y(0.0).length();
        assert!(off < 0.05, "it stays with its feet: {off}");
    }
    assert!((play.feet().length() - 2.8).abs() < 0.2, "{}", play.feet());
    // Every bone stays as long as it was.
    let long = |document: &Document, a: usize, b: usize| {
        let at = |i: usize| document.placed(document.objects()[i].id(), 0.0).unwrap();
        at(a).joint.distance(at(b).joint)
    };
    let objects = project.document().objects();
    for (b, object) in objects.iter().enumerate().skip(1) {
        let a = objects.iter().position(|o| Some(o.id()) == object.parent());
        let a = a.unwrap();
        let [was, now] = [project.document(), &play.stage].map(|d| long(d, a, b));
        assert!((was - now).abs() < 1e-3);
    }
}

#[test]
fn it_stands_as_it_was_posed_when_nothing_else_is_known() {
    let mut project = character("Rig|Wave");
    let id = project.document().objects()[0].id();
    let turn = Edit::Set {
        id,
        property: Property::Rotation,
        frame: 0,
        value: Vec3::Y * 90.0,
    };
    project.edit(turn).unwrap();
    let play = play(&project);
    assert_eq!(play.missing().len(), 4);
    assert!((play.heroes[0].facing - std::f32::consts::FRAC_PI_2).abs() < 1e-3);
    for object in project.document().objects() {
        let [was, now] = [project.document(), &play.stage].map(|d| {
            let placed = d.placed(object.id(), 0.0).unwrap();
            placed.cube.model()
        });
        assert!(was.abs_diff_eq(now, 2e-3), "{}", object.name);
    }
}

#[test]
fn the_player_is_what_was_picked_or_a_character() {
    let mut project = character("Rig|Walk");
    let crate_ = project.add(Object::cube("Crate", Color::WHITE)).unwrap();
    let hat = Object::cube("Hat", Color::WHITE);
    let hat = project.add(hat).unwrap();
    let ann = project.document().objects()[0].id();
    let head = project.document().objects()[2].id();
    let attach = Edit::Attach {
        id: hat,
        to: Some(head),
        frame: 0,
    };
    project.edit(attach).unwrap();
    for picked in [None, Some(crate_), Some(hat), Some(head)] {
        let play = Play::new(project.document(), picked, 0.0).unwrap();
        assert_eq!(play.player(), ann);
        assert!(play.heroes[0].own.contains(&hat) && !play.heroes[0].own.contains(&crate_));
    }
    let boxes = stage(&[(Vec3::ONE, Vec3::ONE)]);
    let second = boxes.document().objects()[1].id();
    let play = Play::new(boxes.document(), Some(second), 0.0).unwrap();
    assert_eq!(play.player(), second);
    assert!(Play::new(Project::default().document(), None, 0.0).is_none());
}

#[test]
fn another_character_is_in_the_way() {
    let mut project = character("Rig|Walk");
    let model = Arc::new(Model::read(person::glb()).unwrap());
    project.add_model(model, "Bob", Vec3::Z * 3.0).unwrap();
    let mut play = play(&project);
    go(&mut play, 6.0, AHEAD);
    assert!((1.8..2.6).contains(&play.feet().z), "{}", play.feet());
}

#[test]
fn one_that_was_made_facing_back_is_turned_around() {
    let project = read(person::faces_back(), "Rig|Walk");
    let mut play = play(&project);
    assert!(play.heroes[0].facing.cos() < -0.99 && play.ways()[0].z < -0.99);
    let hips = |play: &Play| {
        let hips = play.stage.placed(play.player(), 0.0).unwrap().cube.model();
        hips.transform_vector3(Vec3::Z).normalize()
    };
    assert!(hips(&play).z > 0.99, "it stands as it did");
    go(&mut play, 1.0, AHEAD);
    assert!(play.feet().z < -0.5 && hips(&play).z > 0.99);
}

#[test]
fn only_what_is_solid_is_in_the_way() {
    let wall = (Vec3::new(0.0, 1.0, 2.0), Vec3::new(4.0, 2.0, 0.5));
    for role in Role::ALL {
        let mut project = stage(&[wall]);
        let id = project.document().objects()[1].id();
        project.edit(Edit::SetRole(id, role)).unwrap();
        // What is on it is the same.
        let on = Object::cube("On", Color::WHITE).at(Vec3::Y * 9.0);
        let on = project.add(on).unwrap();
        let attach = Edit::Attach {
            id: on,
            to: Some(id),
            frame: 0,
        };
        project.edit(attach).unwrap();
        assert_eq!(project.document().role(on), role);
        let text = project.document().to_json();
        assert_eq!(text.contains("\"role\""), role != Role::Solid);
        assert!(Document::from_json(&text).unwrap() == *project.document());

        if role == Role::Enemy {
            // It doesn't stay where it is.
            project.edit(Edit::SetRole(id, Role::Solid)).unwrap();
            continue;
        }
        let mut play = play(&project);
        let mut touched = false;
        for _ in 0..240 {
            go(&mut play, 1.0 / 60.0, AHEAD);
            touched |= play.touching().contains(&id);
        }
        // A danger throws it back, and the goal or the only coin is the end.
        let ends = matches!(role, Role::Danger | Role::Goal | Role::Coin);
        let stops = role.is_solid() || ends;
        assert_eq!(play.feet().z > 3.0, !stops, "{role:?}");
        assert_eq!(touched, !role.is_solid(), "{role:?}");
        assert!(role == Role::Goal || !play.touching().contains(&id));
        project.undo();
        project.undo();
        project.undo();
        assert_eq!(project.document().role(id), Role::Solid);
    }
}

/// A gate with a way through, a stair in one piece, and a bowl, each made.
#[test]
fn a_made_shape_is_walked_through_and_stood_on() {
    let corners = |all: &[[f32; 2]]| all.iter().map(|at| Corner::sharp(*at)).collect();
    let made = |outline: &[[f32; 2]], thick| {
        let sketch = Sketch {
            outline: corners(outline),
            holes: Vec::new(),
            make: Make::Standing,
            thick,
            soft: 0.2,
        };
        Shape::Made(Arc::new(Form::new(sketch).unwrap()))
    };
    let gate = [
        [-3.0, 0.0],
        [-1.0, 0.0],
        [-1.0, 2.5],
        [1.0, 2.5],
        [1.0, 0.0],
        [3.0, 0.0],
        [3.0, 3.5],
        [-3.0, 3.5],
    ];
    let mut project = stage(&[]);
    let gate = Object::new(made(&gate, 0.6), "Gate", Color::WHITE);
    let gate = gate.at(Vec3::new(0.0, 1.75, 4.0));
    project.add(gate).unwrap();
    let mut through = play(&project);
    head(&mut through, Vec3::Z * 8.0, 4.0, true);
    assert!(through.feet().z > 7.0, "{}", through.feet());
    // And not through its side.
    let mut beside = play(&project);
    head(&mut beside, Vec3::X * 2.0, 2.0, true);
    head(&mut beside, Vec3::new(2.0, 0.0, 8.0), 2.0, true);
    assert!(beside.feet().z < 4.0 - 0.3 - 0.4, "{}", beside.feet());

    // Steps that go up to the right, turned to go up ahead.
    let mut stairs = vec![[0.0, 0.0], [6.0, 0.0]];
    for step in (0..6).rev() {
        let (x, y) = (step as f32, (step + 1) as f32 * 0.15);
        stairs.extend([[x + 1.0, y], [x, y]]);
    }
    stairs.dedup();
    let mut project = stage(&[]);
    let mut stairs = Object::new(made(&stairs, 3.0), "Stairs", Color::WHITE);
    stairs = stairs.at(Vec3::new(0.0, 0.45, 5.0));
    stairs.rotation = Track::new(Vec3::Y * -90.0);
    project.add(stairs).unwrap();
    let mut up = play(&project);
    head(&mut up, Vec3::Z * 7.5, 12.0, false);
    let feet = up.feet();
    assert!((feet.y - 0.9).abs() < 0.03, "{feet}");
}
