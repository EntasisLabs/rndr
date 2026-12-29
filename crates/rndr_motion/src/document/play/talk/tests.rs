use super::super::tests::{play, STILL};
use super::*;
use crate::person;
use crate::{Model, Project, Sound};

const FRAME: f32 = 1.0 / 60.0;
const JUMP: Controls = Controls {
    jump: true,
    ..STILL
};

/// Someone made of shapes, with their feet at `at`.
fn figure(project: &mut Project, name: &str, at: Vec3, role: Role) -> ObjectId {
    let mut body = Object::cube(name, Color::WHITE).at(at + Vec3::Y * 0.7);
    body.scale = Track::new(Vec3::new(0.4, 1.4, 0.3));
    body.role = role;
    let id = project.add(body).unwrap();
    let mut head = Object::cube("Head", Color::WHITE).at(at + Vec3::Y * 1.6);
    head.scale = Track::new(Vec3::splat(0.3));
    let head = project.add(head).unwrap();
    let (to, frame) = (Some(id), 0);
    let attach = Edit::Attach {
        id: head,
        to,
        frame,
    };
    project.edit(attach).unwrap();
    id
}

/// Two heroes two apart and an enemy further on, who all face +Z.
fn three() -> (Play, [ObjectId; 3]) {
    let mut project = Project::default();
    let one = figure(&mut project, "Teo", Vec3::ZERO, Role::Hero);
    let two = figure(&mut project, "Nix", Vec3::X * 2.0, Role::Hero);
    let foe = figure(&mut project, "Boss", Vec3::Z * 5.0, Role::Enemy);
    (play(&project), [one, two, foe])
}

fn wait(play: &mut Play, seconds: f32) -> Vec<PlayEvent> {
    let mut all = Vec::new();
    for _ in 0..(seconds / FRAME).round() as u32 {
        play.step(Duration::from_secs_f32(FRAME), STILL);
        all.extend(play.events());
    }
    all
}

/// Which way the head of someone looks in the picture.
fn head_way(play: &Play, who: ObjectId) -> Vec3 {
    let objects = play.stage.objects();
    let head = |o: &Object| o.name == "Head" && o.parent() == Some(who);
    let at = objects.iter().position(head).unwrap();
    play.scene().cubes[at].rotation * Vec3::Z
}

#[test]
fn lines_come_one_after_the_other_while_the_game_waits() {
    let (mut play, [one, two, foe]) = three();
    play.remove(foe);
    assert!(play.spoken().is_none() && !play.is_talking());
    let lines = [
        Line::new(one, "Hello."),
        Line::new(two, "Hello to you too, my friend."),
    ];
    assert!(play.talk(lines));
    let first = play.spoken().unwrap();
    assert_eq!((first.name, first.words), ("Teo", "Hello."));
    assert!(first.holds && play.is_talking());
    let number = first.number;

    let feet = play.feet();
    let seconds = play.score().seconds;
    let go = Controls {
        go: Vec2::Y,
        ..STILL
    };
    for _ in 0..60 {
        play.step(Duration::from_secs_f32(FRAME), go);
    }
    assert!(play.feet().distance(feet) < 1e-3, "nobody walks off");
    assert_eq!(play.score().seconds, seconds);
    assert!(wait(&mut play, 1.2).is_empty());
    let second = play.spoken().unwrap();
    assert_eq!(second.name, "Nix");
    assert!(second.number > number);
    let events = wait(&mut play, 5.0);
    let ends = events.iter().filter(|e| **e == PlayEvent::Talked);
    assert_eq!(ends.count(), 1);
    assert!(play.spoken().is_none() && !play.is_talking());
    wait(&mut play, 1.0);
    assert!(play.talk.people.is_empty(), "they are like anyone else");
    for _ in 0..60 {
        play.step(Duration::from_secs_f32(FRAME), go);
    }
    assert!(play.feet().distance(feet) > 0.5);
}

#[test]
fn a_press_goes_on_and_does_nothing_else() {
    let (mut play, [one, two, _]) = three();
    let say = |who| Line::new(who, "It is a long story, and I will tell you all of it.");
    play.talk([say(one), say(two)]);
    play.step(Duration::from_secs_f32(FRAME), JUMP);
    assert_eq!(play.spoken().unwrap().who, one, "that was meant to jump");
    wait(&mut play, 0.5);
    play.set_keys(vec![("up".into(), 0)], vec![("up".into(), 0)]);
    wait(&mut play, FRAME);
    assert_eq!(play.spoken().unwrap().who, one);
    play.step(Duration::from_secs_f32(FRAME), JUMP);
    assert_eq!(play.spoken().unwrap().who, two);
    wait(&mut play, 0.5);
    // Any other key does it too, and no rule gets to see that.
    play.set_keys(vec![("open".into(), 1)], vec![("open".into(), 1)]);
    let events = wait(&mut play, FRAME);
    assert_eq!(events, [PlayEvent::Talked]);
    assert!(play.pressed("open").is_empty() && !play.is_held(two, "open"));
    assert!(play.is_on_ground());
}

#[test]
fn who_is_gone_says_nothing() {
    let (mut play, [one, two, foe]) = three();
    assert!(!play.talk([]));
    play.remove(foe);
    assert!(!play.talk([Line::new(foe, "I am not here.")]));
    assert!(play.spoken().is_none());
    let lines = [
        Line::new(foe, "I am not here."),
        Line::new(one, "He is gone."),
        Line::new(two, "Who is?"),
    ];
    play.talk(lines);
    assert_eq!(play.spoken().unwrap().who, one);
    play.remove(two);
    play.next_line();
    assert!(play.spoken().is_none(), "nobody is left to answer");
    play.win();
    assert!(!play.talk([Line::new(one, "It is over.")]));
}

#[test]
fn talk_and_chat_get_out_of_each_others_way() {
    let (mut play, [one, two, _]) = three();
    assert!(play.chat([Line::new(one, "Watch out behind you!")]));
    assert!(!play.is_talking() && !play.spoken().unwrap().holds);
    let feet = play.feet();
    let camera = play.camera();
    let go = Controls {
        go: Vec2::Y,
        ..STILL
    };
    for _ in 0..30 {
        play.step(Duration::from_secs_f32(FRAME), go);
    }
    assert!(play.feet().distance(feet) > 0.2, "the game goes on");
    assert!((play.camera().yaw - camera.yaw).abs() < 1e-3);
    assert!(play.talk([Line::new(two, "We have to talk.")]));
    assert!(!play.chat([Line::new(one, "Now?")]));
    assert_eq!(play.spoken().unwrap().who, two);
    play.stop_talking();
    assert!(play.spoken().is_none());
    // It counts on when the game starts over, or a voice would not start again.
    play.talk([Line::new(two, "Again.")]);
    let number = play.spoken().unwrap().number;
    play.start_over();
    assert!(play.spoken().is_none());
    play.talk([Line::new(two, "Again.")]);
    assert!(play.spoken().unwrap().number > number);
}

#[test]
fn everyone_looks_at_who_speaks() {
    let (mut play, [one, two, foe]) = three();
    let lines = [
        Line::new(one, "You there! What do you want from us?").to(foe),
        Line::new(two, "Leave us alone, whoever you are, or else."),
    ];
    play.talk(lines);
    wait(&mut play, 1.4);
    let toward = |play: &Play, who, whom| {
        let [from, to] = [who, whom].map(|id| play.eyes_of(id).unwrap());
        head_way(play, who).dot((to - from).normalize())
    };
    assert!(toward(&play, one, foe) > 0.95);
    assert!(toward(&play, two, one) > 0.95);
    assert!(toward(&play, foe, one) > 0.95, "it turns round");
    play.next_line();
    wait(&mut play, 1.4);
    assert!(toward(&play, two, one) > 0.95, "that is who spoke before");
    assert!(toward(&play, one, two) > 0.95 && toward(&play, foe, two) > 0.95);
    play.stop_talking();
    wait(&mut play, 1.5);
    let front = play.front_of(one).unwrap();
    assert!(head_way(&play, one).dot(front) > 0.999, "straight ahead");
}

#[test]
fn enemies_and_dangers_wait_until_it_is_over() {
    let (mut play, [one, two, foe]) = three();
    play.rouse(foe);
    wait(&mut play, 0.6);
    let from = play.feet_of(foe).unwrap();
    play.talk([
        Line::new(one, "Wait! We can talk about this, can't we?"),
        Line::new(two, "They won't listen, they never do, not even once."),
    ]);
    let events = wait(&mut play, 5.0);
    let hurts = [PlayEvent::Hit, PlayEvent::Hurt, PlayEvent::Noticed];
    assert!(!events.iter().any(|e| hurts.contains(e)), "{events:?}");
    let to = play.feet_of(foe).unwrap();
    assert!(play.is_talking() && from.distance(to) < 0.6, "{from} {to}");
    play.stop_talking();
    let events = wait(&mut play, 4.0);
    assert!(events.contains(&PlayEvent::Hurt), "{events:?}");
}

#[test]
fn the_camera_shows_who_speaks_and_stays_on_one_side() {
    let (mut play, [one, two, _]) = three();
    let before = play.camera();
    play.talk([
        Line::new(one, "Can you hear me from over there?"),
        Line::new(two, "I can hear you, and I can see you too."),
    ]);
    let mut sides = Vec::new();
    for who in [one, two] {
        wait(&mut play, 0.8);
        let camera = play.camera();
        let at = play.eyes_of(who).unwrap();
        let view = crate::View {
            camera,
            size: [1280.0, 800.0],
        };
        let [x, y] = view.project(at).unwrap();
        assert!((440.0..840.0).contains(&x) && (160.0..420.0).contains(&y));
        let face = play.front_of(who).unwrap();
        assert!(
            (camera.eye() - at).normalize().dot(face) > 0.6,
            "from ahead"
        );
        sides.push(camera.eye().z > at.z);
        play.next_line();
    }
    assert_eq!(sides[0], sides[1], "nobody seems to turn round");
    wait(&mut play, 0.1);
    assert!((play.camera().yaw - before.yaw).abs() < 1e-3);
    assert!((play.camera().distance - before.distance).abs() < 0.2);
}

#[test]
fn a_wall_is_never_between_the_camera_and_a_face() {
    let mut project = Project::default();
    let one = figure(&mut project, "Teo", Vec3::ZERO, Role::Hero);
    let two = figure(&mut project, "Nix", Vec3::X * 1.4, Role::Hero);
    for z in [-0.6, 0.6] {
        let mut wall = Object::cube("Wall", Color::WHITE).at(Vec3::new(0.0, 1.5, z));
        wall.scale = Track::new(Vec3::new(9.0, 3.0, 0.1));
        project.add(wall).unwrap();
    }
    let mut play = play(&project);
    for who in [one, two] {
        play.talk([Line::new(who, "It is narrow in here, isn't it?")]);
        wait(&mut play, 0.5);
        let eye = play.camera().eye();
        assert!(eye.z.abs() < 0.55, "{eye}");
        let at = play.eyes_of(who).unwrap();
        assert!(eye.distance(at) < 3.0 && eye.distance(at) > 0.4);
    }
}

/// Someone with a face, whose shapes are called this, and who stands somewhere.
fn faces(names: [&str; 2]) -> (Play, ObjectId) {
    let mut file = person::face::parts();
    for mesh in file.json["meshes"].as_array_mut().unwrap() {
        for name in mesh["extras"]["targetNames"].as_array_mut().unwrap() {
            let known = ["smile", "blink"];
            let known = known
                .iter()
                .position(|n| name.as_str().is_some_and(|name| name.ends_with(n)));
            if let Some(at) = known {
                *name = names[at].into();
            }
        }
    }
    let mut project = Project::default();
    let model = Arc::new(Model::read(file.write()).unwrap());
    project.add_model(model, "Ann", Vec3::ZERO).unwrap();
    let who = project.document().characters[0].bones[0];
    (play(&project), who)
}

fn shape(play: &Play, who: ObjectId, name: &str) -> f32 {
    let names = play.stage.morphs(who);
    let at = names.iter().position(|n| *n == name).unwrap();
    play.scene().skins[0].morphs.get(at).copied().unwrap_or(0.0)
}

#[test]
fn a_mouth_moves_with_the_words_whatever_its_shapes_are_called() {
    for [open, smile] in [
        ["Mouth open", "Smile"],
        ["jawOpen", "mouthSmileLeft"],
        ["Fcl_MTH_A", "Fcl_ALL_Fun"],
        ["face_viseme_aa", "Happy"],
    ] {
        let (mut play, who) = faces([open, smile]);
        assert_eq!(shape(&play, who, open), 0.0);
        play.talk([Line::new(who, "Aha. A map!").feeling(Feeling::Happy)]);
        let mut seen: Vec<f32> = Vec::new();
        for _ in 0..80 {
            wait(&mut play, FRAME);
            seen.push(shape(&play, who, open));
        }
        let most = seen.iter().copied().fold(0.0, f32::max);
        assert!(most > 0.4 && most <= 1.0, "{open}: {most}");
        // It closes between the two sentences.
        let closes = seen.iter().skip_while(|now| **now < 0.3);
        let opens = closes.skip_while(|now| **now > 0.02);
        assert!(opens.copied().fold(0.0, f32::max) > 0.3, "{open}");
        assert!(shape(&play, who, smile) > 0.5, "{smile}");
        play.stop_talking();
        wait(&mut play, 1.0);
        // It smiled that much before.
        assert!((shape(&play, who, smile) - 0.25).abs() < 0.01);
        assert!(shape(&play, who, open) < 0.01);
    }
}

#[test]
fn a_recording_says_how_long_a_line_is() {
    let (_, who) = faces(["Mouth open", "Smile"]);
    let mut project = Project::default();
    let model = Arc::new(Model::read(person::face::glb()).unwrap());
    project.add_model(model, "Ann", Vec3::ZERO).unwrap();
    let hum = (0..24_000).map(|at| (at as f32 * 0.1).sin() * 0.3);
    let hum = crate::speech::tests::wav(8000, hum);
    let sound = Arc::new(Sound::read(hum).unwrap());
    let track = SoundTrack::whole("Hum", sound, 1.0);
    let called = Edit::SetSoundCalled("hum".into(), Some(track));
    project.edit(called).unwrap();
    let mut play = play(&project);
    play.talk([Line::new(who, "Hm.").voice("hum")]);
    assert!(play.spoken().unwrap().voice.is_some());
    wait(&mut play, 3.0);
    let spoken = play.spoken().unwrap();
    assert!((2.9..3.1).contains(&spoken.seconds));
    assert!(wait(&mut play, 0.6).contains(&PlayEvent::Talked));
    // One that isn't there is only read.
    play.talk([Line::new(who, "Hm.").voice("nothing")]);
    assert!(play.spoken().unwrap().voice.is_none());
}
