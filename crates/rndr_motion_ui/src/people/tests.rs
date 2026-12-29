use std::path::PathBuf;

use rndr_kit::Harness;
use rndr_motion::{Object, Property, Shape};

use super::*;

type Ui = Harness<Editor>;

const LIST: &str = "middle/side/list";

fn open() -> Ui {
    let mut ui = Harness::build(Editor::empty(), (1240.0, 780.0), |_| {});
    crate::install(ui.app());
    ui.frame();
    act(&mut ui, Act::MakePerson);
    ui
}

fn act(ui: &mut Ui, act: Act) {
    rndr_kit::update(ui.app().world_mut(), |e: &mut Editor| e.act(act));
    ui.frame();
}

fn who(ui: &Ui) -> &Someone {
    ui.screen().someone.as_ref().expect("someone is made")
}

/// The first bone of everyone in the scene.
fn roots(ui: &Ui) -> Vec<Object> {
    let objects = ui.screen().document().objects().iter();
    let roots = objects.filter(|o| o.shape == Shape::Bone && o.parent().is_none());
    roots.cloned().collect()
}

/// A place for files that is gone after the test.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn someone_new_goes_into_the_scene_and_can_be_changed_there() {
    let mut ui = open();
    assert!(roots(&ui).is_empty());
    ui.set(
        &format!("{LIST}/Body/body/build/number/Height/set/slider"),
        2.0,
    )
    .unwrap();
    assert_eq!(who(&ui).person().unwrap().build.tall, 2.0);
    ui.press("bar/undo").unwrap();
    assert_eq!(who(&ui).person().unwrap().build.tall, 1.72);
    ui.press("bar/redo").unwrap();
    ui.type_text("bar/name", "Nix").unwrap();
    ui.press("bar/right/done").unwrap();
    ui.run("gone bar/right/done").unwrap();
    let [root] = &roots(&ui)[..] else {
        panic!("there is one of them");
    };
    let name = root.name.clone();
    assert!(name.contains("Nix"), "{name}");
    let tall = ui.screen().document().model(root.id()).unwrap().size().y;
    assert!((1.9..2.2).contains(&tall), "{tall}");

    // They don't just stand there, and all of that is one step.
    assert_eq!(ui.screen().document().blocks(root.id()).len(), 1);
    act(&mut ui, Act::Undo);
    assert!(roots(&ui).is_empty());
    act(&mut ui, Act::Redo);
    act(&mut ui, Act::Select(crate::editor::Pick::Object(root.id())));

    // They do something in the scene, and go on with that in other clothes.
    let moves = Edit::Set {
        id: root.id(),
        property: Property::Position,
        frame: 20,
        value: Vec3::new(3.0, 1.0, 0.0),
    };
    rndr_kit::update(ui.app().world_mut(), |e: &mut Editor| {
        e.project.edit(moves).unwrap();
    });
    let at = |ui: &Ui| roots(ui)[0].position.at(20.0);
    let was = at(&ui);
    act(&mut ui, Act::ChangePerson);
    ui.press("middle/side/tabs/tab/Clothes").unwrap();
    ui.press(&format!("{LIST}/Clothes/clothes/others/rows/1/cut/Jacket"))
        .unwrap();
    ui.press("bar/right/done").unwrap();
    assert_eq!(roots(&ui).len(), 1);
    assert_eq!(roots(&ui)[0].name, name);
    assert!(at(&ui).distance(was) < 1e-3);
    let model = ui.screen().document().model(roots(&ui)[0].id()).unwrap();
    let person = Person::from_glb(model.file()).unwrap();
    assert!(person.clothes.iter().any(|g| g.cut == Cut::Jacket));
}

#[test]
fn going_back_asks_only_when_something_would_be_lost() {
    let mut ui = open();
    ui.press("bar/leave").unwrap();
    ui.run("gone bar/leave").unwrap();
    act(&mut ui, Act::MakePerson);
    ui.press("middle/side/tabs/tab/Hair").unwrap();
    ui.press(&format!("{LIST}/Hair/hair/hair/rows/4/kind/Bun"))
        .unwrap();
    assert!(ui.screen().is_changed());
    ui.press("bar/leave").unwrap();
    ui.press("leaving/stay").unwrap();
    assert_eq!(who(&ui).person().unwrap().hair, Some(Hair::Bun));
    ui.press("bar/leave").unwrap();
    ui.press("leaving/leave").unwrap();
    assert!(ui.screen().someone.is_none() && roots(&ui).is_empty());
}

#[test]
fn what_cant_be_worn_together_comes_off() {
    let mut ui = open();
    act(&mut ui, Act::Person(PersonAct::Tab(PersonTab::Clothes)));
    act(&mut ui, Act::Person(PersonAct::Wear(Cut::Skirt)));
    act(&mut ui, Act::Person(PersonAct::Wear(Cut::Boots)));
    let cuts = |ui: &Ui| -> Vec<Cut> {
        let person = who(ui).person().unwrap();
        person.clothes.iter().map(|g| g.cut).collect()
    };
    assert_eq!(cuts(&ui), [Cut::Tee, Cut::Skirt, Cut::Boots]);
    // The sliders are for what was put on last.
    act(
        &mut ui,
        Act::Person(PersonAct::Slide(PersonNumber::Length, 0.9)),
    );
    act(&mut ui, Act::LetGo);
    assert_eq!(who(&ui).person().unwrap().clothes[2].length, 0.9);
    act(&mut ui, Act::Delete);
    assert_eq!(cuts(&ui), [Cut::Tee, Cut::Skirt]);
}

#[test]
fn chance_only_changes_what_the_screen_is_about() {
    let mut ui = open();
    let before = who(&ui).person().unwrap().clone();
    act(&mut ui, Act::Person(PersonAct::Tab(PersonTab::Face)));
    act(&mut ui, Act::Person(PersonAct::Chance));
    let after = who(&ui).person().unwrap().clone();
    assert_ne!(after.build.details, before.build.details);
    assert_eq!((&after.clothes, after.hair), (&before.clothes, before.hair));
    act(&mut ui, Act::Undo);
    assert_eq!(*who(&ui).person().unwrap(), before);
}

#[test]
fn someone_new_is_real_and_can_be_simple() {
    let mut ui = open();
    assert_eq!(who(&ui).person().unwrap().style, Style::Real);
    ui.press("middle/side/tabs/tab/Face").unwrap();
    ui.press(&format!("{LIST}/Face/face/groups/rows/1/group/Make-up"))
        .unwrap();
    ui.set(
        &format!("{LIST}/Face/face/details/number/Freckles/set/slider"),
        0.6,
    )
    .unwrap();
    assert_eq!(who(&ui).person().unwrap().complexion.freckles, 0.6);
    // A colour for the lips puts some on.
    let red = Color::rgb(0.7, 0.1, 0.2);
    act(
        &mut ui,
        Act::Person(PersonAct::Color(PersonPart::Lips, red)),
    );
    act(&mut ui, Act::LetGo);
    let look = who(&ui).person().unwrap().complexion;
    assert!(look.lipstick > 0.5 && (look.lip_color[0] - 0.7).abs() < 1e-3);
    ui.press("middle/side/tabs/tab/Hair").unwrap();
    act(&mut ui, Act::Person(PersonAct::Hair(Some(Hair::Bob))));
    let fringe = format!("{LIST}/Hair/hair/hangs/number/Fringe/set/slider");
    ui.set(&fringe, 0.5).unwrap();
    assert_eq!(who(&ui).person().unwrap().fringe, 0.5);

    // What only shows on someone real isn't offered for others.
    ui.press("middle/side/tabs/tab/Body").unwrap();
    ui.press(&format!("{LIST}/Body/body/drawn/kind/Simple"))
        .unwrap();
    assert_eq!(who(&ui).person().unwrap().style, Style::Simple);
    ui.press("middle/side/tabs/tab/Hair").unwrap();
    ui.run(&format!("gone {fringe}")).unwrap();
}

#[test]
fn bones_and_weights_are_changed_by_hand() {
    let mut ui = open();
    ui.press("middle/center/tools/rest/hand").unwrap();
    let rig = |ui: &Ui| who(ui).character().unwrap().rig.clone();
    let count = rig(&ui).bones().count();
    let find = |ui: &Ui, name: &str| rig(ui).find(name).unwrap();
    let neck = find(&ui, "Neck");
    act(&mut ui, Act::Person(PersonAct::Bone(neck)));
    ui.press("middle/inspector/bone/does/add").unwrap();
    let scarf = who(&ui).bone.unwrap();
    assert_eq!(rig(&ui).bone(scarf).unwrap().parent(), Some(neck));
    act(&mut ui, Act::Person(PersonAct::BoneName("Scarf".into())));
    act(&mut ui, Act::Person(PersonAct::BoneTo(2, 0.2)));
    let bone = rig(&ui).bone(scarf).unwrap().clone();
    assert_eq!((&bone.name[..], bone.at.z), ("Scarf", 0.2));

    // It can hang from the head, but the head not from it then.
    let head = find(&ui, "Head");
    act(&mut ui, Act::Person(PersonAct::AttachBone));
    act(&mut ui, Act::Person(PersonAct::Bone(head)));
    assert_eq!(rig(&ui).bone(scarf).unwrap().parent(), Some(head));
    act(&mut ui, Act::Person(PersonAct::Bone(head)));
    act(&mut ui, Act::Person(PersonAct::AttachBone));
    act(&mut ui, Act::Person(PersonAct::Bone(scarf)));
    assert_eq!(rig(&ui).bone(head).unwrap().parent(), Some(neck));

    // The brush reaches the skin under the pointer.
    act(&mut ui, Act::Person(PersonAct::Bone(scarf)));
    ui.press("middle/side/tabs/tab/Weights").unwrap();
    let moved = |ui: &Ui| {
        let own = who(ui).character().unwrap();
        let points = own.mesh.points();
        points.filter(|(_, p)| p.weights.share(scarf) > 0.1).count()
    };
    assert_eq!(moved(&ui), 0);
    ui.drag_on("middle/center/viewport", &[[356.0, 260.0], [358.0, 266.0]])
        .unwrap();
    let painted = moved(&ui);
    assert!(painted > 10, "{painted}");
    // One stroke is one step.
    act(&mut ui, Act::Undo);
    assert_eq!(moved(&ui), 0);
    act(&mut ui, Act::Redo);

    ui.press("bar/right/done").unwrap();
    let root = roots(&ui)[0].id();
    assert_eq!(ui.screen().document().bones(root).len(), count + 1);
    // There are no sliders for them any more.
    act(&mut ui, Act::ChangePerson);
    assert!(who(&ui).person().is_none());
    assert_eq!(moved_after(&ui, "Scarf"), painted);

    // And they come back with undo while they are made.
    ui.press("bar/leave").unwrap();
    act(&mut ui, Act::MakePerson);
    ui.press("middle/center/tools/rest/hand").unwrap();
    ui.press("bar/undo").unwrap();
    ui.run("expect middle/side/tabs/tab/Clothes").unwrap();
}

fn moved_after(ui: &Ui, bone: &str) -> usize {
    let own = who(ui).character().unwrap();
    let bone = own.rig.find(bone).unwrap();
    let points = own.mesh.points();
    points.filter(|(_, p)| p.weights.share(bone) > 0.1).count()
}

#[test]
fn pictures_materials_and_files_stay_with_them() {
    let folder = Folder::new("rndr-person");
    let picture = folder.0.join("checks.png");
    let checks = include_bytes!("../../../rndr_character/tests/files/checks.png");
    std::fs::write(&picture, checks).unwrap();
    let mut ui = open();
    act(&mut ui, Act::Person(PersonAct::Tab(PersonTab::Clothes)));
    ui.press("middle/inspector/part/pictures/open").unwrap();
    ui.press("middle/inspector/part/pictures/each/Color/pick")
        .unwrap();
    ui.choose_file(Some(&picture)).unwrap();
    ui.frame();
    assert!(who(&ui).person().unwrap().clothes[0].maps.color.is_some());

    // The file has the sliders and the picture.
    let file = folder.0.join("teo.glb");
    ui.press("bar/right/file").unwrap();
    ui.choose_file(Some(&file)).unwrap();
    ui.frame();
    let written = Person::from_glb(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(&written, who(&ui).person().unwrap());

    // What isn't a picture says so, and changes nothing.
    act(&mut ui, Act::Person(PersonAct::Pick(PersonPart::Skin)));
    let note = |e: &mut Editor| {
        e.use_picture(&file, PersonPart::Skin, PersonPicture::Bumps);
        e.someone.as_ref().unwrap().note()
    };
    let mut said = String::new();
    rndr_kit::update(ui.app().world_mut(), |e: &mut Editor| said = note(e));
    assert!(said.contains("Can't use that picture"), "{said}");

    ui.press("middle/center/tools/rest/hand").unwrap();
    ui.press("middle/side/tabs/tab/Materials").unwrap();
    let gold = Color::rgb(1.0, 0.8, 0.2);
    let part = PersonPart::Material(0);
    act(&mut ui, Act::Person(PersonAct::Color(part, gold)));
    act(&mut ui, Act::Person(PersonAct::Metal(part, 1.0)));
    act(&mut ui, Act::LetGo);
    ui.press("bar/right/done").unwrap();
    act(&mut ui, Act::ChangePerson);
    let material = who(&ui).character().unwrap().materials[0].clone();
    assert_eq!(material.metallic, 1.0);
    assert!((material.color.g - 0.8).abs() < 1e-3);
}

#[test]
fn a_window_never_waits_for_them() {
    let mut ui = open();
    rndr_kit::update(ui.app().world_mut(), |e: &mut Editor| e.waits = false);
    act(
        &mut ui,
        Act::Person(PersonAct::Slide(PersonNumber::Tall, 2.1)),
    );
    act(
        &mut ui,
        Act::Person(PersonAct::Slide(PersonNumber::Tall, 2.2)),
    );
    act(&mut ui, Act::LetGo);
    assert!(ui.screen().has_person_news());
    let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while ui.screen().has_person_news() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(5));
        ui.frame();
    }
    // It is of what there was last, whatever was begun before that.
    let seen = who(&ui).stage.as_ref().unwrap();
    assert_eq!(seen.version, who(&ui).version);
    assert!(seen.model.size().y > 2.15);
}
