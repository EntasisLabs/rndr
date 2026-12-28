use super::*;
use crate::{person, Project};

fn add(project: &mut Project, name: &str, at: Vec3, size: Vec3) -> ObjectId {
    let mut object = Object::cube(name, Color::WHITE).at(at);
    object.scale = Track::new(size);
    project.add(object).unwrap()
}

fn at(project: &Project, id: ObjectId, frame: f32) -> Vec3 {
    project.document().placed(id, frame).unwrap().cube.position
}

fn key(project: &mut Project, id: ObjectId, property: Property, frame: u32, value: Vec3) {
    let edits = vec![
        Edit::AddKey(id, property, frame),
        Edit::Set {
            id,
            property,
            frame,
            value,
        },
    ];
    project.edit(Edit::All(edits)).unwrap();
}

/// A post with an arm on it, and a box beside them.
fn scene() -> (Project, [ObjectId; 3]) {
    let mut project = Project::default();
    let post = Object::cube("Post", Color::WHITE).at(Vec3::new(1.0, 0.5, 0.0));
    let arm = Object::cube("Arm", Color::WHITE).at(Vec3::X);
    let post = project.add_group(vec![(post, None), (arm, Some(0))]);
    let post = post.unwrap();
    let arm = ObjectId(post.0 + 1);
    let beside = add(&mut project, "Box", Vec3::new(3.0, 0.5, 0.0), Vec3::ONE);
    (project, [post, arm, beside])
}

#[test]
fn several_move_together_and_parts_only_once() {
    let (mut project, [post, arm, beside]) = scene();
    key(
        &mut project,
        beside,
        Property::Position,
        60,
        Vec3::new(3.0, 2.5, 0.0),
    );
    let before = project.document().clone();
    let by = Vec3::new(0.5, 1.0, -2.0);
    let ids = vec![arm, post, beside];
    let shift = Shift::by(ids.clone(), by, 0);
    project.edit(Edit::Shift(shift)).unwrap();
    for id in ids {
        for frame in [0.0, 60.0] {
            let was = before.placed(id, frame).unwrap().cube.position;
            assert_eq!(at(&project, id, frame), was + by, "{id:?} {frame}");
        }
    }
    project.undo();
    assert_eq!(project.document(), &before, "one step");
}

#[test]
fn several_turn_and_grow_about_one_point() {
    let (mut project, [post, arm, beside]) = scene();
    let shift = Shift {
        turn: Vec3::Y * 90.0,
        grow: 2.0,
        about: Vec3::new(2.0, 0.0, 0.0),
        ..Shift::by(vec![post, beside], Vec3::ZERO, 0)
    };
    project.edit(Edit::Shift(shift)).unwrap();
    for (id, want) in [
        (post, Vec3::new(2.0, 1.0, 2.0)),
        (arm, Vec3::new(2.0, 1.0, 0.0)),
        (beside, Vec3::new(2.0, 1.0, -2.0)),
    ] {
        let now = project.document().placed(id, 0.0).unwrap().cube;
        assert!(now.position.distance(want) < 1e-4, "{}", now.position);
        assert_eq!(now.scale, Vec3::splat(2.0));
        assert!((now.rotation * Vec3::X).distance(Vec3::NEG_Z) < 1e-4);
    }
    let before = project.document().clone();
    let bad = |grow| Shift {
        grow,
        ..Shift::by(vec![post], Vec3::ZERO, 0)
    };
    let error = |of| Err(EditError::Value(of));
    let shifted = project.edit(Edit::Shift(bad(0.0)));
    assert_eq!(shifted, error(Property::Scale));
    let shifted = project.edit(Edit::Shift(bad(1e9)));
    assert_eq!(shifted, error(Property::Position));
    assert_eq!(project.document(), &before);
}

#[test]
fn a_copy_has_everything_but_the_id_and_the_name() {
    let (mut project, [post, arm, _]) = scene();
    let ink = Ink {
        points: vec![[5.0, 5.0]],
        color: Color::BLACK,
        width: 3.0,
    };
    project.edit(Edit::Draw(arm, Face::Top, ink)).unwrap();
    project.edit(Edit::SetRole(post, Role::Danger)).unwrap();
    key(&mut project, arm, Property::Rotation, 30, Vec3::Y * 90.0);
    let copied = Arc::new(project.document().copy(&[arm, post], 0).unwrap());
    let paste = |by| Edit::Paste {
        copied: Arc::clone(&copied),
        by,
        frame: 0,
    };
    project.edit(paste(Vec3::Z * 2.0)).unwrap();
    project.edit(paste(Vec3::Z * 4.0)).unwrap();
    let document = project.document();
    assert_eq!(document.objects().len(), 7);
    let names: Vec<&str> = document.objects().iter().map(|o| &*o.name).collect();
    assert_eq!(names[3..], ["Post 2", "Arm", "Post 3", "Arm"]);
    let [new_post, new_arm] = [&document.objects()[3], &document.objects()[4]];
    assert_eq!(new_arm.parent(), Some(new_post.id()));
    let old = document.object(arm).unwrap();
    assert_eq!(
        (&new_arm.drawings, &new_arm.rotation),
        (&old.drawings, &old.rotation)
    );
    assert_eq!(document.role(new_arm.id()), Role::Danger);
    let far = at(&project, new_arm.id(), 0.0) - at(&project, arm, 0.0);
    assert_eq!(far, Vec3::Z * 2.0);
    assert_eq!(&Document::from_json(&document.to_json()).unwrap(), document);

    // A part stays on what it was on, or stands alone.
    let hand = project.document().copy(&[arm], 0).unwrap();
    let by = Vec3::Y;
    for (copied, on) in [(hand.clone(), Some(post)), (hand.alone(), None)] {
        let copied = Arc::new(copied);
        project
            .edit(Edit::Paste {
                copied,
                by,
                frame: 0,
            })
            .unwrap();
        let new = project.document().objects().last().unwrap();
        assert_eq!(
            (new.name.as_str(), new.parent()),
            (if on.is_some() { "Arm 2" } else { "Arm 3" }, on)
        );
        assert!(at(&project, new.id(), 0.0).distance(at(&project, arm, 0.0) + by) < 1e-5);
    }
}

#[test]
fn a_copied_character_keeps_its_model_and_its_animations() {
    let model = Arc::new(Model::read(person::glb()).unwrap());
    let mut project = Project::default();
    let first = project.add_model(model, "Ann", Vec3::ZERO).unwrap();
    let perform = Edit::Perform {
        id: first,
        clip: 0,
        frame: 0,
        repeat: false,
    };
    project.edit(perform).unwrap();
    // Any bone stands for all of it.
    let hand = project.document().objects().last().unwrap().id();
    let copied = Arc::new(project.document().copy(&[hand], 0).unwrap());
    let by = Vec3::X * 2.0;
    let paste = Edit::Paste {
        copied: Arc::clone(&copied),
        by,
        frame: 0,
    };
    let count = project.document().objects().len();
    project.edit(paste.clone()).unwrap();
    let document = project.document();
    assert_eq!(document.objects().len(), 2 * count);
    let new = document.objects()[count].id();
    assert_eq!(document.object(new).unwrap().name, "Ann 2");
    let [a, b] = [&document.characters[0], &document.characters[1]];
    assert!(Arc::ptr_eq(&a.model, &b.model), "one model for both");
    assert_ne!(a.blocks[0].id, b.blocks[0].id);
    for frame in [0.0, 12.0] {
        for index in 0..count {
            let [was, now] = [index, index + count].map(|i| {
                let id = document.objects()[i].id();
                document.placed(id, frame).unwrap().cube.position
            });
            assert!(now.distance(was + by) < 1e-4);
        }
    }
    assert_eq!(&Document::from_json(&document.to_json()).unwrap(), document);
    // Its animation is its own.
    let block = document.blocks(new)[0].id;
    project.edit(Edit::RemoveBlock(block)).unwrap();
    assert_eq!(project.document().blocks(first).len(), 1);

    // At another frame rate, it takes as long as before.
    project.edit(Edit::SetFps(60)).unwrap();
    project.edit(paste).unwrap();
    let document = project.document();
    let last = document.objects().last().unwrap().id();
    assert_eq!(
        document.blocks(last)[0].frames,
        document.blocks(first)[0].frames
    );
    Document::from_json(&document.to_json()).unwrap();
}

#[test]
fn a_copied_leg_lets_go_of_the_ground() {
    let mut project = Project::default();
    let part = |name: &str, at: Vec3| Object::cube(name, Color::WHITE).at(at);
    let parts = vec![
        (part("Hips", Vec3::Y * 2.0), None),
        (part("Thigh", Vec3::ZERO), Some(0)),
        (part("Shin", Vec3::new(0.0, -1.0, 0.1)), Some(1)),
        (part("Foot", Vec3::NEG_Y).to_plant(), Some(2)),
    ];
    let hips = project.add_group(parts).unwrap();
    let ids = [0, 1, 2, 3].map(|i| ObjectId(hips.0 + i));
    for (from, planted) in [(0, true), (1, false), (2, false), (3, false)] {
        let copied = Arc::new(project.document().copy(&[ids[from]], 0).unwrap());
        for copied in [Arc::new((*copied).clone().alone()), copied] {
            let paste = Edit::Paste {
                copied,
                by: Vec3::X,
                frame: 0,
            };
            project.edit(paste).unwrap();
            let document = project.document();
            let foot = document.objects().last().unwrap();
            assert_eq!(foot.is_planted(), planted);
            let went = at(&project, foot.id(), 0.0) - at(&project, ids[3], 0.0);
            assert!(went.distance(Vec3::X) < 1e-3, "{from} {went}");
            Document::from_json(&document.to_json()).unwrap();
            project.undo();
        }
    }
}

#[test]
fn things_are_put_down_on_what_is_under_them() {
    let mut project = Project::default();
    let table = add(
        &mut project,
        "Table",
        Vec3::new(0.0, 0.5, 0.0),
        Vec3::new(3.0, 1.0, 3.0),
    );
    let low = add(&mut project, "Low", Vec3::new(0.5, 4.0, 0.0), Vec3::ONE);
    let high = add(&mut project, "High", Vec3::new(0.7, 7.0, 0.0), Vec3::ONE);
    let ball = Object::new(Shape::Sphere, "Ball", Color::WHITE).at(Vec3::new(9.0, 3.0, 0.0));
    let ball = project.add(ball).unwrap();
    let before = project.document().clone();
    let ids = vec![high, ball, low];
    project.edit(Edit::Drop { ids, frame: 0 }).unwrap();
    for (id, y) in [(low, 1.5), (high, 2.5), (ball, 0.5), (table, 0.5)] {
        assert!((at(&project, id, 0.0).y - y).abs() < 1e-3, "{id:?}");
    }
    let once = project.document().clone();
    let ids = vec![high, ball, low];
    project.edit(Edit::Drop { ids, frame: 0 }).unwrap();
    assert_eq!(project.document(), &once, "they are down already");
    project.undo();
    assert_eq!(project.document(), &before);

    // What is stuck in something gets out at the top, but a wall that it only
    // pokes into isn't climbed.
    let stuck = add(
        &mut project,
        "Stuck",
        Vec3::new(1.0, 0.4, 1.0),
        Vec3::splat(0.4),
    );
    add(
        &mut project,
        "Wall",
        Vec3::new(6.0, 2.0, 0.0),
        Vec3::new(1.0, 4.0, 4.0),
    );
    let beside = add(&mut project, "Beside", Vec3::new(5.2, 1.0, 0.0), Vec3::ONE);
    let ids = vec![stuck, beside];
    project.edit(Edit::Drop { ids, frame: 0 }).unwrap();
    assert!((at(&project, stuck, 0.0).y - 1.2).abs() < 1e-3);
    assert!((at(&project, beside, 0.0).y - 0.5).abs() < 1e-3);
}

#[test]
fn a_character_is_put_down_on_its_feet() {
    let model = Arc::new(Model::read(person::glb()).unwrap());
    let mut project = Project::default();
    let floor = Vec3::new(9.0, 0.1, 9.0);
    add(&mut project, "Floor", Vec3::Y * 0.05, floor);
    let ann = project.add_model(model, "Ann", Vec3::Y * 3.0).unwrap();
    let start = at(&project, ann, 0.0).y;
    for _ in 0..2 {
        let ids = vec![ann];
        project.edit(Edit::Drop { ids, frame: 0 }).unwrap();
        assert!((start - at(&project, ann, 0.0).y - 2.9).abs() < 1e-3);
    }
    // Nothing new goes where she is.
    let over = Vec3::Y;
    let place = project.document().free_place(Vec3::ONE, over, 0.5, 0.0);
    assert!(place.x.abs().max(place.z.abs()) > 0.5, "{place}");
}

#[test]
fn new_things_find_a_place_with_room() {
    let mut project = Project::default();
    let table = Vec3::new(5.0, 1.0, 5.0);
    add(&mut project, "Table", Vec3::new(0.0, 0.5, 0.0), table);
    let place = |project: &Project, size, near| project.document().free_place(size, near, 0.5, 0.0);
    let top = Vec3::Y;
    assert_eq!(place(&project, Vec3::ONE, top), top, "on the table");
    add(&mut project, "Box", Vec3::new(0.0, 1.5, 0.0), Vec3::ONE);
    let beside = place(&project, Vec3::ONE, Vec3::Y * 2.0);
    assert_eq!(
        beside,
        Vec3::new(1.0 + 0.5, 1.0, 0.0),
        "not on the box, or in it"
    );
    // A wall doesn't fit on the table, nor half on it.
    let wall = place(&project, Vec3::new(5.0, 2.0, 0.5), top);
    assert_eq!(wall.y, 0.0);
    assert!(wall.x.abs() > 5.0 || wall.z.abs() > 2.75, "{wall}");
    // A floor goes under everything, once.
    let floor = Vec3::new(8.0, 0.1, 8.0);
    let first = place(&project, floor, top);
    assert_eq!(first, Vec3::ZERO);
    add(&mut project, "Floor", first + Vec3::Y * 0.05, floor);
    assert_eq!(place(&project, floor, Vec3::Y * 0.1), Vec3::X * 8.0);
}

#[test]
fn a_character_grows_with_its_skin_and_animations_and_stays_so() {
    let mut project = Project::default();
    let model = Arc::new(Model::read(person::glb()).unwrap());
    let id = project.add_model(model, "Person", Vec3::X).unwrap();
    let (clip, frame, repeat) = (0, 0, true);
    let perform = Edit::Perform {
        id,
        clip,
        frame,
        repeat,
    };
    project.edit(perform.clone()).unwrap();
    let joints = |document: &Document, frame| -> Vec<Vec3> {
        let objects = document.objects().iter();
        objects
            .map(|o| document.placed(o.id(), frame).unwrap().joint)
            .collect()
    };
    let first = project.document().clone();
    let about = Vec3::X;
    let grow = Shift {
        grow: 0.5,
        about,
        ..Shift::by(vec![id], Vec3::ZERO, 0)
    };
    project.edit(Edit::Shift(grow.clone())).unwrap();
    let small = project.document().clone();
    for frame in [0.0, 7.0, 13.0] {
        let both = joints(&first, frame).into_iter().zip(joints(&small, frame));
        for (was, now) in both {
            let half = about + (was - about) * 0.5;
            assert!(now.distance(half) < 1e-3, "{now} {half}");
        }
    }
    let size = |d: &Document| d.characters[0].model.size();
    assert!((size(&small) * 2.0).distance(size(&first)) < 1e-4);

    // Its animations are made for that size from then on.
    let again = small.characters[0].blocks[0].id;
    project.edit(Edit::RemoveBlock(again)).unwrap();
    project.edit(perform).unwrap();
    let both = joints(&small, 7.0)
        .into_iter()
        .zip(joints(project.document(), 7.0));
    for (was, now) in both {
        assert!(was.distance(now) < 1e-3, "{was} {now}");
    }
    let read = Document::from_json(&small.to_json()).unwrap();
    assert_eq!(read, small);
    assert_eq!(size(&read), size(&small));
    for _ in 0..3 {
        project.undo();
    }
    assert_eq!(project.document(), &first);
    let huge = Shift { grow: 1e6, ..grow };
    assert!(project.edit(Edit::Shift(huge)).is_err());
    assert_eq!(project.document(), &first);
}

#[test]
fn a_moment_of_a_game_can_have_its_own_sound() {
    use crate::{Moment, PlayEvent, Sound, SoundTrack};
    let mut file = b"RIFF\x34\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
    file.extend(8000u32.to_le_bytes());
    file.extend(16000u32.to_le_bytes());
    file.extend(b"\x02\0\x10\0data\x10\0\0\0");
    file.extend([0, 64].repeat(8));
    let sound = Arc::new(Sound::read(file).unwrap());
    let track = SoundTrack::whole("Ding", sound, 0.5);
    let mut project = Project::default();
    let before = project.document().clone();
    let coin = Moment::On(PlayEvent::Coin);
    for moment in [coin, Moment::Music] {
        let set = Edit::SetSoundOf(moment, Some(track.clone()));
        project.edit(set).unwrap();
    }
    let document = project.document();
    assert_eq!(document.sound_of(coin), Some(&track));
    assert_eq!(document.sound_of(Moment::On(PlayEvent::Won)), None);
    let read = Document::from_json(&document.to_json()).unwrap();
    assert_eq!(&read, document);
    let loud = SoundTrack::whole("Ding", Arc::clone(track.sound()), 9.0);
    assert!(project.edit(Edit::SetSoundOf(coin, Some(loud))).is_err());
    project.edit(Edit::SetSoundOf(coin, None)).unwrap();
    assert_eq!(project.document().sound_of(coin), None);
    (0..3).for_each(|_| {
        project.undo();
    });
    assert_eq!(project.document(), &before);
}
