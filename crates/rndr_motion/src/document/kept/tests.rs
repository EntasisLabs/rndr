use super::*;
use crate::form::{Corner, Make, Sketch};
use crate::person;
use crate::Project;

fn form(high: f32) -> Arc<Form> {
    let corners = [[-1.0, 0.0], [1.0, 0.0], [1.0, high], [-1.0, high]];
    let sketch = Sketch {
        outline: corners.map(Corner::sharp).into(),
        holes: Vec::new(),
        make: Make::Standing,
        thick: 0.5,
        soft: 0.0,
    };
    Arc::new(Form::new(sketch).unwrap())
}

fn made(form: &Arc<Form>, name: &str) -> Object {
    Object::new(Shape::Made(Arc::clone(form)), name, Color::WHITE)
}

fn keep(project: &mut Project, ids: &[ObjectId], name: &str) {
    let what = project.document().as_one(ids, 0).unwrap();
    let what = Arc::new(what);
    let name = name.into();
    project.edit(Edit::Keep { name, what }).unwrap();
}

fn paste(project: &mut Project, index: usize, by: Vec3) {
    let copied = Arc::clone(project.document().kept()[index].what());
    let frame = 0;
    project.edit(Edit::Paste { copied, by, frame }).unwrap();
}

#[test]
fn several_things_are_put_away_as_one_and_used_again() {
    let mut project = Project::default();
    let mut wall = Object::cube("Wall", Color::WHITE);
    wall.scale = Track::new(Vec3::new(4.0, 2.0, 0.2));
    let wall = project.add(wall).unwrap();
    let knob = Object::cube("Knob", Color::WHITE).at(Vec3::new(1.0, 0.5, 0.3));
    let knob = project.add(knob).unwrap();
    keep(&mut project, &[knob, wall], "House");
    let before = project.document().clone();
    assert_eq!(before.objects().len(), 2);
    assert!(before.objects().iter().all(|o| o.parent().is_none()));

    paste(&mut project, 0, Vec3::X * 10.0);
    let all = project.document().objects();
    let [new_wall, new_knob] = [&all[2], &all[3]];
    assert_eq!(new_knob.parent(), Some(new_wall.id()), "on the largest");
    let at = |id| project.document().placed(id, 0.0).unwrap().cube.position;
    assert!((at(new_knob.id()) - at(knob) - Vec3::X * 10.0).length() < 1e-4);

    keep(&mut project, &[wall], "House");
    let names: Vec<_> = project.document().kept().iter().map(|k| &k.name).collect();
    assert_eq!(names, ["House", "House 2"]);
    project.edit(Edit::RenameKept(1, "Wall".into())).unwrap();
    project.edit(Edit::Forget(0)).unwrap();
    assert_eq!(project.document().kept()[0].name, "Wall");
    assert_eq!(project.document().objects().len(), 4);
    assert!(project.edit(Edit::Forget(1)).is_err());
    project.undo();
    assert_eq!(project.document().kept().len(), 2);
}

/// A coin on a house would be a wall as well, so those stay apart.
#[test]
fn a_part_of_something_can_be_put_away_and_the_file_opened_again() {
    let mut project = Project::default();
    let wall = project.add(Object::cube("Wall", Color::WHITE)).unwrap();
    let knob = project.add(Object::cube("Knob", Color::WHITE)).unwrap();
    let to = Some(wall);
    let attach = Edit::Attach {
        id: knob,
        to,
        frame: 0,
    };
    project.edit(attach).unwrap();
    let what = Arc::new(project.document().copy(&[knob], 0).unwrap());
    let name = "Knob".into();
    project.edit(Edit::Keep { name, what }).unwrap();
    let again = Document::from_json(&project.document().to_json()).unwrap();
    assert_eq!(&again, project.document());
}

#[test]
fn what_differs_in_a_game_isnt_joined() {
    let mut project = Project::default();
    let first = project.add(Object::cube("Block", Color::WHITE)).unwrap();
    let mut coin = Object::cube("Coin", Color::WHITE);
    coin.role = Role::Coin;
    let second = project.add(coin).unwrap();
    let one = project.document().as_one(&[first, second], 0).unwrap();
    let mut objects = one.document().objects().iter();
    assert!(objects.all(|o| o.parent().is_none()));
}

#[test]
fn what_was_put_away_is_in_the_file_but_not_in_a_game() {
    let mut project = Project::default();
    let mut thing = made(&form(1.0), "Thing");
    let ink = Ink {
        points: vec![[10.0, 20.0]],
        color: Color::BLACK,
        width: 9.0,
    };
    thing.drawings.insert(Face::Front, vec![ink].into());
    let id = project.add(thing).unwrap();
    keep(&mut project, &[id], "Thing");
    let model = Arc::new(Model::read(person::glb()).unwrap());
    let ann = project.add_model(model, "Ann", Vec3::ZERO).unwrap();
    keep(&mut project, &[ann], "Ann");
    let text = project.document().to_json();
    let read = Document::from_json(&text).unwrap();
    assert!(read == *project.document());
    let [first, second] = [
        read.objects()[0].form().unwrap(),
        read.kept()[0].form().unwrap(),
    ];
    assert!(Arc::ptr_eq(first, second), "it is there once");
    assert!(read.kept()[1].form().is_none());
    assert!(read.to_play().kept().is_empty());

    let bad = text.replace("\"ground\": 0.0", "\"ground\": 1e999");
    assert!(Document::from_json(&bad).is_err());
    let plain = Document::default().to_json();
    assert!(!plain.contains("kept"), "{plain}");
}

#[test]
fn a_new_form_goes_everywhere_the_old_one_is_and_keeps_its_place() {
    let (low, high) = (form(1.0), form(3.0));
    let mut project = Project::default();
    let mut big = made(&low, "Big").at(Vec3::new(5.0, 1.0, 0.0));
    big.scale = Track::new(low.size() * 2.0);
    let big = project.add(big).unwrap();
    let other = project.add(made(&form(2.0), "Other")).unwrap();
    let child = made(&low, "Child").at(Vec3::Y * 2.0);
    let parts = vec![(made(&low, "Parent"), None), (child, Some(0))];
    let parent = project.add_group(parts).unwrap();
    keep(&mut project, &[big], "Big");
    let ink = Ink {
        points: vec![[100.0, 100.0]],
        color: Color::BLACK,
        width: 9.0,
    };
    let draw = |face| Edit::Draw(big, face, ink.clone());
    project.edit(draw(Face::Front)).unwrap();
    let share = |project: &Project| {
        let object = project.document().object(big).unwrap();
        let [x, y] = object.drawings[&Face::Front].inks()[0].points[0];
        let [w, h] = object.paper(Face::Front).size;
        [x / w, y / h]
    };
    let was = share(&project);

    let edit = Edit::Reshape {
        from: Arc::clone(&low),
        to: Arc::clone(&high),
    };
    project.edit(edit).unwrap();
    let document = project.document();
    let cube = |id| document.placed(id, 0.0).unwrap().cube;
    let grown = cube(big);
    assert_eq!(grown.scale, Vec3::new(4.0, 6.0, 1.0));
    assert_eq!(grown.position, Vec3::new(5.0, 3.0, 0.0), "it still stands");
    let now = share(&project);
    assert!((was[0] - now[0]).abs() + (was[1] - now[1]).abs() < 1e-4);
    assert_eq!(*document.object(other).unwrap().form().unwrap(), form(2.0));
    assert_eq!(document.kept()[0].form(), Some(&high));
    // What something is on stays where that is.
    let on = document.objects().iter().find(|o| o.name == "Child");
    let below = cube(parent);
    let low = below.position.y - below.scale.y * 0.5;
    assert!(low.abs() < 1e-4, "{low}");
    let above = cube(on.unwrap().id());
    let low = above.position.y - above.scale.y * 0.5;
    assert!((low - 2.0).abs() < 1e-4, "{low}");

    // A spun one has no front to draw on but the one that goes round.
    let mut spun = high.sketch().unwrap().clone();
    spun.make = Make::Lying;
    let to = Arc::new(Form::new(spun).unwrap());
    let edit = Edit::Reshape { from: high, to };
    project.edit(edit).unwrap();
    let big = project.document().object(big).unwrap();
    assert!(big.drawings.is_empty());
}
