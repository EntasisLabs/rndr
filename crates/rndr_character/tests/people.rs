//! What a made person has to hold, seen from outside.

use std::collections::BTreeSet;
use std::sync::Arc;

use rndr_character::glam::Vec3;
use rndr_character::{
    Beard, Build, Character, Complexion, Cut, Finish, Garment, Hair, Material, Mesh, Person,
    Picture, Stuff, Style, Worn,
};
use rndr_core::Color;
use rndr_motion::{Edit, Model, Motions, Object, Project, Shape};

fn checks() -> Picture {
    Picture::new(include_bytes!("files/checks.png").to_vec()).expect("a picture")
}

fn wears(cuts: &[Cut]) -> Vec<Garment> {
    let cloth = Finish::cloth(0.4, 0.3, 0.6);
    cuts.iter().map(|cut| Garment::new(*cut, cloth)).collect()
}

fn small() -> Person {
    Person {
        build: Build {
            man: 0.0,
            tall: 1.55,
            weight: 0.8,
            ..Build::default()
        },
        hair: Some(Hair::Long),
        clothes: wears(&[Cut::Tee, Cut::Skirt, Cut::Boots]),
        ..Person::default()
    }
}

fn large() -> Person {
    let mut large = Person {
        build: Build {
            man: 1.0,
            tall: 2.0,
            muscle: 1.0,
            ..Build::default()
        },
        hair: Some(Hair::Spiky),
        beard: Some(Beard::Full),
        clothes: wears(&[Cut::Shirt, Cut::Tie, Cut::Blazer, Cut::Trousers, Cut::Shoes]),
        ..Person::default()
    };
    large.build.set("Jaw width", 0.7);
    large.clothes[0].maps.color = Some(checks());
    large
}

fn real() -> Person {
    Person {
        style: Style::Real,
        hair: Some(Hair::Bun),
        fringe: 0.7,
        locks: 0.6,
        beard: Some(Beard::Short),
        complexion: Complexion {
            freckles: 0.5,
            lipstick: 0.4,
            ..Complexion::default()
        },
        clothes: wears(&[Cut::Turtleneck, Cut::Hoodie, Cut::Headphones, Cut::Trousers]),
        ..small()
    }
}

fn names(character: &Character) -> Vec<String> {
    character
        .rig
        .bones()
        .map(|(_, bone)| bone.name.clone())
        .collect()
}

fn ends(mesh: &Mesh) -> [Vec3; 2] {
    let used: BTreeSet<_> = mesh
        .faces()
        .flat_map(|(_, f)| &f.corners)
        .map(|c| c.point)
        .collect();
    let used = used.into_iter().filter_map(|id| mesh.point(id));
    used.fold(
        [Vec3::INFINITY, Vec3::NEG_INFINITY],
        |[low, high], point| [low.min(point.at), high.max(point.at)],
    )
}

#[test]
fn a_model_of_them_is_as_large_and_moves() {
    for person in [small(), large()] {
        let character = person.character();
        let model = character.model().expect("a model");
        let [low, high] = ends(&character.mesh);
        assert!((model.size() - (high - low)).abs().max_element() < 0.01);
        assert!(
            low.y.abs() < 1e-3,
            "they stand on the ground, not at {}",
            low.y
        );
        assert!(high.y > person.build.tall, "with shoes and hair on");
        let clips: Vec<_> = model.clips().iter().map(|clip| clip.name()).collect();
        for word in [
            "Idle", "Walk", "Run", "Jump", "Punch", "Kick", "Block", "Hurt",
        ] {
            assert!(clips.contains(&word), "no {word} in {clips:?}");
        }
        assert!(model.clips().iter().all(|clip| clip.seconds() > 0.2));
    }
}

#[test]
fn everyone_has_the_same_bones_and_shapes() {
    let (small, large) = (small().character(), large().character());
    assert_eq!(names(&small), names(&large));
    let shapes = |c: &Character| {
        c.mesh
            .shapes
            .iter()
            .map(|s| s.name.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(shapes(&small), shapes(&large));
    assert!(shapes(&small).iter().any(|name| name == "Smile"));
    for character in [&small, &large] {
        for (_, point) in character.mesh.points() {
            let shares = point.weights.shares();
            let sum: f32 = shares.iter().map(|(_, share)| share).sum();
            assert!((1..=4).contains(&shares.len()) && (sum - 1.0).abs() < 1e-4);
        }
    }
}

#[test]
fn a_file_has_all_of_a_character() {
    let before = large().character();
    let file = before.to_glb().expect("a file");
    let after = Character::read(file.clone()).expect("the same again");
    assert_eq!(names(&after), names(&before));
    for (_, bone) in before.rig.bones() {
        let id = after.rig.find(&bone.name).expect("it is there");
        let other = after.rig.bone(id).expect("it is there");
        assert!(other.at.distance(bone.at) < 1e-4, "{}", bone.name);
    }
    let materials = |c: &Character| {
        c.materials
            .iter()
            .map(|m| m.name.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(materials(&after), materials(&before));
    let shirt = |c: &Character| {
        let mut all = c.materials.iter();
        all.find(|m| m.name == Cut::Shirt.name())
            .cloned()
            .expect("a shirt")
    };
    assert_eq!(shirt(&after).maps.color, Some(checks()));
    assert_eq!(after.motions.len(), before.motions.len());
    for (a, b) in after.motions.iter().zip(&before.motions) {
        assert_eq!(a.name, b.name);
        assert!((a.seconds() - b.seconds()).abs() < 1e-3);
    }
    let shapes = |c: &Character| {
        c.mesh
            .shapes
            .iter()
            .map(|s| s.name.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(shapes(&after), shapes(&before));
    let count = |c: &Character| -> usize {
        let faces = c.mesh.faces();
        faces.map(|(_, face)| c.mesh.triangles(face).len()).sum()
    };
    assert_eq!(count(&after), count(&before));
    let ([a, b], [c, d]) = (ends(&after.mesh), ends(&before.mesh));
    assert!(a.distance(c) < 1e-4 && b.distance(d) < 1e-4);
    // Changed by hand, and written once more.
    let mut after = after.by_hand();
    after.materials[0] = Material::new("Gold", Color::rgb(0.9, 0.7, 0.2));
    let again = after.to_glb().expect("a file");
    assert!(Model::read(again.clone()).is_ok());
    assert_eq!(
        Character::read(again.clone()).expect("it").materials[0].name,
        "Gold"
    );
    assert_eq!(Person::from_glb(&file), Some(large()));
    assert_eq!(
        Person::from_glb(&again),
        None,
        "it isn't who the list says any more"
    );
}

#[test]
fn what_came_from_a_file_fits_whoever_wears_it() {
    // A hat, made for someone small.
    let made_for = small().build;
    let mut hat = Character::default();
    let bone = hat.rig.add_bone("Hat", None, Vec3::ZERO).expect("a bone");
    hat.materials
        .push(Material::new("Felt", Color::rgb(0.2, 0.2, 0.2)));
    let ring = |hat: &mut Character, y: f32, wide: f32| {
        [0, 1, 2, 3, 4, 5, 6, 7].map(|n| {
            let (sin, cos) = (n as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
            let at = Vec3::new(cos * wide, y, sin * wide + 0.02);
            hat.mesh.add_point(at, rndr_character::Weights::of(bone))
        })
    };
    let (low, high) = (ring(&mut hat, 1.5, 0.12), ring(&mut hat, 1.62, 0.08));
    for n in 0..8 {
        let next = (n + 1) % 8;
        let corners = [low[n], high[n], high[next], low[next]];
        let corners = corners.map(|p| rndr_character::Corner::new(p, Default::default()));
        hat.mesh.add_face(corners.into(), 0).expect("a side");
    }
    let hat = Worn::read("Hat", hat.to_glb().expect("a file"), &made_for).expect("a hat");
    assert!(!hat.hides_skin);

    let height = |person: &Person| {
        let made = person.character();
        let slot = made
            .materials
            .iter()
            .position(|m| m.name == "Felt")
            .expect("the hat");
        let head = made.rig.find("Head").expect("a head");
        let on = made.mesh.faces().filter(|(_, face)| face.material == slot);
        let points: BTreeSet<_> = on.flat_map(|(_, f)| &f.corners).map(|c| c.point).collect();
        let points: Vec<_> = points
            .iter()
            .filter_map(|id| made.mesh.point(*id))
            .collect();
        assert!(
            points.iter().all(|p| p.weights.share(head) > 0.8),
            "it goes with the head"
        );
        points.iter().map(|p| p.at.y).sum::<f32>() / points.len() as f32
    };
    let mut people = [small(), large()];
    for person in &mut people {
        person.worn.push(hat.clone());
        person.clothes.clear();
    }
    let [low, high] = [height(&people[0]), height(&people[1])];
    assert!((low - 1.56).abs() < 0.02, "it is where it was: {low}");
    assert!(
        (high - low - 0.45).abs() < 0.08,
        "it is on the other head: {high}"
    );
    let file = people[1].to_glb().expect("a file");
    assert_eq!(Person::from_glb(&file).as_ref(), Some(&people[1]));
}

#[test]
fn one_does_what_another_can() {
    let mut project = Project::default();
    let add = |project: &mut Project, person: &Person, x: f32| {
        let model = Arc::new(person.model().expect("a model"));
        project
            .add_model(model, "Someone", Vec3::X * x)
            .expect("room for one")
    };
    let first = add(&mut project, &small(), 0.0);
    let second = add(&mut project, &large(), 1.0);
    let file = large().to_glb().expect("a file");
    let motions = Arc::new(Motions::read(file).expect("it has some"));
    project
        .edit(Edit::Borrow {
            id: first,
            name: "Large".into(),
            motions,
        })
        .expect("they are built alike");
    for id in [first, second] {
        let perform = Edit::Perform {
            id,
            clip: 2,
            frame: 0,
            repeat: true,
        };
        project.edit(perform).expect("they can");
    }
}

#[test]
fn other_clothes_change_nothing_else() {
    let mut project = Project::default();
    let mut person = small();
    let model = Arc::new(person.model().expect("a model"));
    let id = project
        .add_model(model, "Nix", Vec3::X)
        .expect("room for one");
    let named = |project: &Project, name: &str| {
        let mut all = project.document().objects().iter();
        all.find(|o| o.name == name).map(rndr_motion::Object::id)
    };
    let hand = named(&project, "RightHand").expect("a hand");
    let hammer = Object::new(Shape::Cube, "Hammer", Color::WHITE);
    let hammer = project.add(hammer).expect("a hammer");
    let (to, frame) = (Some(hand), 0);
    let hold = Edit::Attach {
        id: hammer,
        to,
        frame,
    };
    project.edit(hold).expect("it can be held");
    let clips = project.document().clips(id).len();
    let punch = Edit::Perform {
        id,
        clip: 4,
        frame: 3,
        repeat: false,
    };
    project.edit(punch).expect("a punch");
    let joint = |project: &Project, id, frame| {
        let placed = project.document().placed(id, frame);
        placed.expect("it is there").joint
    };
    let was: Vec<Vec3> = (0..20).map(|f| joint(&project, hand, f as f32)).collect();
    let held = joint(&project, hammer, 9.0).distance(joint(&project, hand, 9.0));

    person.clothes = wears(&[Cut::Jacket, Cut::Trousers, Cut::Boots]);
    person.hair = Some(Hair::Bun);
    let model = Arc::new(person.model().expect("a model"));
    project
        .edit(Edit::SwapModel { id, model })
        .expect("they are who they were");
    assert_eq!(project.document().clips(id).len(), clips);
    assert_eq!(project.document().blocks(id).len(), 1);
    for (frame, was) in was.iter().enumerate() {
        let now = joint(&project, hand, frame as f32);
        assert!(now.distance(*was) < 0.01, "{frame}: {now} was {was}");
    }
    let now = joint(&project, hammer, 9.0).distance(joint(&project, hand, 9.0));
    assert!((now - held).abs() < 1e-3);

    // Someone else altogether, who is much taller, on the same floor.
    let model = Arc::new(large().model().expect("a model"));
    let edit = Edit::SwapModel { id, model };
    project.edit(edit).expect("their bones are the same");
    let foot = named(&project, "LeftToeBase").expect("toes");
    let low = joint(&project, foot, 0.0).y;
    assert!((0.0..0.12).contains(&low), "they stand on the floor: {low}");
    let head = named(&project, "Head").expect("a head");
    assert!(joint(&project, head, 0.0).y > 1.6);
    let json = project.document().to_json();
    let again = rndr_motion::Document::from_json(&json).expect("it can be read");
    assert_eq!(again, *project.document());
}

/// Someone who fights can change into something else at any moment.
#[test]
fn clothes_change_while_it_is_played() {
    use std::time::Duration;

    use rndr_motion::{Controls, Play};

    let plain = Person {
        clothes: vec![Garment::new(Cut::Tee, Finish::cloth(0.9, 0.9, 0.9))],
        ..Person::default()
    };
    let mut dressed = plain.clone();
    let red = Finish::leather(0.7, 0.1, 0.1);
    let mut jacket = Garment::new(Cut::Jacket, red);
    jacket.loose = 1.0;
    dressed
        .clothes
        .extend([jacket, Garment::new(Cut::Boots, red)]);
    let mut taller = dressed.clone();
    taller.build.tall += 0.2;
    let [plain, dressed, taller] = [plain, dressed, taller].map(|p| Arc::new(p.model().unwrap()));

    let start = |model: &Arc<Model>| {
        let mut project = Project::default();
        let id = project.add_model(Arc::clone(model), "Nix", Vec3::ZERO);
        let id = id.unwrap();
        (Play::new(project.document(), Some(id), 0.0).unwrap(), id)
    };
    let (mut play, nix) = start(&plain);
    let (mut other, _) = start(&dressed);
    let walk = Controls {
        go: [0.0, 1.0].into(),
        ..Controls::default()
    };
    let step = |play: &mut Play| play.step(Duration::from_millis(16), walk);
    for _ in 0..40 {
        step(&mut play);
        step(&mut other);
    }
    let before = play.scene();
    assert!(play.wear(nix, &dressed));
    let after = play.scene();
    let places = |scene: &rndr_motion::Scene3d| -> Vec<Vec3> {
        let cubes = scene.cubes.iter();
        cubes.flat_map(|c| [c.position, c.scale]).collect()
    };
    assert_eq!(places(&before), places(&after), "they stand as they stood");
    // It looks as if they had it on from the start.
    let (scene, other) = (play.scene(), other.scene());
    let mut apart = Vec::new();
    for x in 0..12 {
        for y in 0..12 {
            let at = [x, y].map(|n| 0.4 + n as f32 / 12.0 * 0.2);
            let [one, two] = [&scene, &other].map(|s| s.pick(at, 1.0).map(|hit| hit.distance));
            if let (Some(one), Some(two)) = (one, two) {
                apart.push(one - two);
            }
        }
    }
    apart.sort_by(f32::total_cmp);
    assert!(apart.len() > 15, "{}", apart.len());
    // They don't stand in quite the same place, as a wide coat has its middle elsewhere.
    // The shape of them is the same.
    let [least, most] = [1, 9].map(|part| apart[apart.len() * part / 10]);
    assert!(most - least < 0.02, "{apart:?}");
    // And back again, but not into someone else.
    assert!(play.wear(nix, &plain));
    assert!(!play.wear(nix, &taller));
    for _ in 0..10 {
        step(&mut play);
    }
}

/// The lowest and the highest place of one of its materials.
fn part(character: &Character, name: &str) -> [Vec3; 2] {
    let at = character.materials.iter().position(|m| m.name == name);
    let faces = character
        .mesh
        .faces()
        .filter(|(_, f)| Some(f.material) == at);
    let points = faces.flat_map(|(_, f)| f.corners.iter().map(|c| c.point));
    let places = points.filter_map(|id| Some(character.mesh.point(id)?.at));
    places.fold([Vec3::INFINITY, Vec3::NEG_INFINITY], |[low, high], at| {
        [low.min(at), high.max(at)]
    })
}

#[test]
fn someone_real_has_strands_and_says_what_light_does_in_them() {
    let person = real();
    let made = person.character();
    let stuff = |name: &str| {
        let of = made.materials.iter().find(|m| m.name == name);
        of.unwrap_or_else(|| panic!("there is no {name}")).stuff
    };
    assert_eq!(stuff("Skin"), Stuff::Skin);
    assert_eq!(stuff("Hair"), Stuff::Hair);
    assert_eq!(stuff("Beard"), Stuff::Hair);
    assert_eq!(stuff("Eyes"), Stuff::Eye);
    assert_eq!(stuff("Hooded jacket"), Stuff::Cloth);
    let skin = made.materials.iter().find(|m| m.name == "Skin").unwrap();
    assert!(skin.maps.color.is_some() && skin.maps.surface.is_some());

    // All of it is there again after a file, and so is who they are.
    let file = person.to_glb().unwrap();
    assert_eq!(Person::from_glb(&file).unwrap(), person);
    let read = Character::read(file).unwrap();
    let all = |of: &Character| -> Vec<Stuff> { of.materials.iter().map(|m| m.stuff).collect() };
    assert_eq!(all(&read), all(&made));
    let model = person.model().unwrap();
    assert!((model.size().y - ends(&made.mesh)[1].y).abs() < 0.05);
}

#[test]
fn someone_real_is_as_large_as_someone_simple() {
    for hair in Hair::ALL {
        let mut person = Person {
            hair: Some(hair),
            style: Style::Real,
            ..large()
        };
        let real = person.character();
        person.style = Style::Simple;
        let simple = person.character();
        assert_eq!(names(&real), names(&simple));
        for name in ["Skin", "Shirt", "Hair"] {
            // Hair that is all paint has no strands.
            if name == "Hair" && hair == Hair::Buzz {
                continue;
            }
            let [low, high] = part(&real, name);
            assert!(low.is_finite() && high.is_finite(), "{name}, {hair:?}");
            let [a, b] = part(&simple, name);
            let off = (low - a).abs().max((high - b).abs()).max_element();
            assert!(
                off < if name == "Hair" { 0.14 } else { 0.03 },
                "{off} for {name}, {hair:?}"
            );
        }
    }
}

#[test]
fn a_fringe_comes_down_as_far_as_someone_wants() {
    let low = |fringe: f32| {
        let person = Person {
            style: Style::Real,
            hair: Some(Hair::Swept),
            fringe,
            ..large()
        };
        let made = person.character();
        let at = made.materials.iter().position(|m| m.name == "Hair");
        let faces = made.mesh.faces().filter(|(_, f)| Some(f.material) == at);
        let points = faces.flat_map(|(_, f)| f.corners.iter().map(|c| c.point));
        let places = points.filter_map(|id| Some(made.mesh.point(id)?.at));
        // In front of the forehead.
        let front = places.filter(|at| at.x.abs() < 0.03 && at.z > 0.10);
        front.map(|at| at.y).fold(f32::INFINITY, f32::min)
    };
    let [none, some, all] = [0.0, 0.5, 1.0].map(low);
    assert!(all + 0.01 < some && some < none, "{none}, {some}, {all}");
}

#[test]
fn what_a_head_has_on_goes_around_any_head() {
    for person in [small(), large()] {
        let person = Person {
            clothes: wears(&[Cut::Headphones, Cut::Headband]),
            hair: None,
            ..person
        };
        let made = person.character();
        let [_, top] = part(&made, "Skin");
        for name in ["Headphones", "Headband"] {
            let [low, high] = part(&made, name);
            // Over it, but not far.
            let over = high.y - top.y;
            assert!(
                (-0.03..0.05).contains(&over),
                "{name} is {over} over the head"
            );
            assert!((low.x + high.x).abs() < 0.01, "{name} is to one side");
        }
        let [low, _] = part(&made, "Headphone pads");
        assert!(low.y > top.y - 0.25, "they are on the ears");
    }
}

#[test]
fn a_picture_on_clothes_is_seen_whole() {
    for cut in [Cut::Tee, Cut::Trousers, Cut::Skirt] {
        let person = Person {
            clothes: wears(&[cut]),
            ..small()
        };
        let made = person.character();
        let at = made.materials.iter().position(|m| m.name == cut.name());
        let faces = made.mesh.faces().filter(|(_, f)| Some(f.material) == at);
        let uvs = faces.flat_map(|(_, f)| f.corners.iter().map(|c| c.uv.to_array()));
        let (mut low, mut high) = ([1.0_f32; 2], [0.0_f32; 2]);
        for uv in uvs {
            for axis in 0..2 {
                low[axis] = low[axis].min(uv[axis]);
                high[axis] = high[axis].max(uv[axis]);
            }
        }
        assert!(low.iter().chain(&high).all(|n| (0.0..=1.0).contains(n)));
        let most = (high[0] - low[0]).max(high[1] - low[1]);
        assert!(most > 0.4, "{} is on {most} of it", cut.name());
    }
}

/// The strongest and the weakest that a shape of someone's face is in Play.
fn played(person: &Person, seconds: f32, controls: rndr_motion::Controls, shape: &str) -> [f32; 2] {
    let model = Arc::new(person.model().unwrap());
    let mut project = Project::default();
    let id = project.add_model(model, "Nix", Vec3::ZERO).unwrap();
    let shapes = project.document().morphs(id);
    let shape = shapes.iter().position(|name| *name == shape).unwrap();
    let mut play = rndr_motion::Play::new(project.document(), Some(id), 0.0).unwrap();
    let mut ends = [f32::INFINITY, f32::NEG_INFINITY];
    for _ in 0..(seconds * 60.0) as usize {
        play.step(std::time::Duration::from_micros(16_667), controls);
        let now = play.scene().skins[0].morphs[shape];
        ends = [ends[0].min(now), ends[1].max(now)];
    }
    ends
}

#[test]
fn someone_who_is_played_blinks_and_shows_what_they_do() {
    use rndr_motion::Controls;

    let still = Controls::default();
    let goes = Controls {
        go: [0.0, 1.0].into(),
        ..still
    };
    for controls in [still, goes] {
        let [open, closed] = played(&small(), 6.5, controls, "Blink");
        assert!(open == 0.0 && closed > 0.8, "{open} {closed}");
    }
    let hits = Controls {
        punch: true,
        ..still
    };
    assert_eq!(played(&small(), 0.6, still, "Brows down"), [0.0; 2]);
    assert!(played(&small(), 0.6, hits, "Brows down")[1] > 0.5);
}

#[test]
fn a_blink_closes_the_eyes_of_everyone() {
    let mut wide = small();
    wide.build.set("Eye size", 1.0);
    wide.build.set("Eye open", 1.0);
    for person in [small(), large(), wide] {
        let character = person.character();
        let mesh = &character.mesh;
        let blink = mesh.shapes.iter().find(|s| s.name == "Blink").unwrap();
        let lashes = character.materials.iter().position(|m| m.name == "Lashes");
        let faces = mesh.faces().map(|(_, face)| face);
        let faces = faces.filter(|face| Some(face.material) == lashes);
        let points: BTreeSet<_> = faces.flat_map(|f| &f.corners).map(|c| c.point).collect();
        let at = |id| mesh.point(id).unwrap().at;
        let sum: f32 = points.iter().map(|id| at(*id).y).sum();
        let middle = sum / points.len() as f32;
        // How far the lashes above are from those below.
        let gap = |much: f32| {
            let mean = |is_upper: bool| {
                let lid = points.iter().filter(|id| (at(**id).y > middle) == is_upper);
                let high = lid.map(|id| {
                    let by = blink.moves.get(id).copied().unwrap_or_default();
                    at(*id).y + by.y * much
                });
                let high: Vec<f32> = high.collect();
                high.iter().sum::<f32>() / high.len() as f32
            };
            mean(true) - mean(false)
        };
        let (open, closed) = (gap(0.0), gap(1.0));
        assert!(closed < open * 0.4, "{open} {closed}");
    }
}

#[test]
fn hair_swings_and_ends_as_it_began() {
    for style in [Style::Simple, Style::Real] {
        let person = Person {
            style,
            hair: Some(Hair::Ponytail),
            ..small()
        };
        let character = person.character();
        let tail = character.rig.find("HairBack2").unwrap();
        // It moves some of the hair.
        let points = character.mesh.points();
        let moved = points.filter(|(_, p)| p.weights.shares().iter().any(|(b, _)| *b == tail));
        assert!(moved.count() > 8);
        for motion in &character.motions {
            let track = motion.bones.iter().find(|t| t.bone == tail).unwrap();
            let (first, last) = (track.turns[0], track.turns[track.turns.len() - 1]);
            assert!(first.1.angle_between(last.1) < 1e-3, "{}", motion.name);
            assert!((last.0 - motion.seconds()).abs() < 1e-3);
            let far = |(_, turn): &(f32, rndr_character::glam::Quat)| turn.angle_between(first.1);
            let far = track.turns.iter().map(far).fold(0.0, f32::max);
            assert!(far.is_finite() && far > 0.002, "{} {far}", motion.name);
            if ["Run", "Spin"].contains(&&motion.name[..]) {
                assert!(far > 0.1, "{} {far}", motion.name);
            }
            // No jumps from one key to the next, the last to the first too.
            let steps = track.turns.windows(2);
            let most = steps.map(|two| two[0].1.angle_between(two[1].1));
            let most = most.fold(0.0, f32::max);
            assert!(most < 0.6, "{} {most}", motion.name);
        }
    }
}

#[test]
fn who_was_made_before_hair_could_swing_can_be_changed() {
    let mut old = small().character();
    let is_hair = |name: &str| name.contains("Hair");
    let hair: Vec<_> = { old.rig.bones() }
        .filter(|(_, bone)| is_hair(&bone.name))
        .map(|(id, _)| id)
        .collect();
    assert_eq!(hair.len(), 7);
    for id in hair {
        assert!(old.rig.remove_bone(&mut old.mesh, id));
    }
    let mut project = Project::default();
    let old = Arc::new(old.model().unwrap());
    let id = project.add_model(old, "Nix", Vec3::ZERO).unwrap();
    let walks = Edit::Perform {
        id,
        clip: 1,
        frame: 0,
        repeat: true,
    };
    project.edit(walks).unwrap();
    let model = Arc::new(small().model().unwrap());
    project.edit(Edit::SwapModel { id, model }).unwrap();
    let names = project.document().bones(id).iter();
    let names = names.filter_map(|id| project.document().object(*id));
    assert_eq!(names.filter(|o| is_hair(&o.name)).count(), 7);
}
