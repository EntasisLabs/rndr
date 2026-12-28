use super::*;
use crate::{Corner, Make, Object, Project, Sketch, Track};

fn put(shape: Shape, size: Vec3, at: Vec3) -> Object {
    let mut object = Object::new(shape, "Thing", Color::WHITE).at(at / Printer::UNIT);
    object.scale = Track::new(size / Printer::UNIT);
    object
}

fn sketches() -> Vec<Sketch> {
    let square = |half: f32| {
        let corners = [[-half, -half], [half, -half], [half, half], [-half, half]];
        corners.map(Corner::sharp).to_vec()
    };
    let round = |half: f32| {
        square(half)
            .into_iter()
            .map(|c| Corner::round(c.at))
            .collect::<Vec<_>>()
    };
    let mut all = Vec::new();
    for make in [Make::Standing, Make::Lying] {
        for soft in [0.0, 0.3, 1.0] {
            for (outline, holes) in [
                (square(1.0), vec![]),
                (round(1.0), vec![]),
                (square(1.0), vec![square(0.4)]),
                (round(1.0), vec![round(0.5)]),
            ] {
                all.push(Sketch {
                    outline,
                    holes,
                    make,
                    thick: 0.5,
                    soft,
                });
            }
        }
    }
    let mut spun = square(0.5);
    spun.iter_mut().for_each(|c| c.at[0] += 1.0);
    let mut touching = square(0.5);
    touching.iter_mut().for_each(|c| c.at[0] += 0.5);
    for outline in [spun, touching, round(1.0)] {
        all.push(Sketch {
            outline,
            holes: vec![],
            make: Make::Spun,
            thick: 0.5,
            soft: 0.0,
        });
    }
    all
}

const SHEET: Vec3 = Vec3::new(40.0, 4.0, 30.0);

fn hole(mut object: Object) -> Object {
    object.hole = true;
    object
}

/// On a printer bed.
fn bed(objects: Vec<Object>) -> (Project, Vec<ObjectId>) {
    let mut project = Project::default();
    project
        .edit(Edit::SetPrinter(Some(Printer::default())))
        .unwrap();
    let ids = objects.into_iter().map(|o| project.add(o).unwrap());
    let ids = ids.collect();
    (project, ids)
}

fn volume(project: &Project) -> f32 {
    let print = Workshop::default().print(project.document(), 0.0);
    print.map_or(0.0, |print| print.volume() * 1000.0)
}

fn troubles(project: &Project) -> Vec<Trouble> {
    let fixes = Workshop::default().check(project.document(), 0.0);
    fixes.iter().map(|fix| fix.trouble).collect()
}

/// Do what it says about its only trouble.
fn fix(project: &mut Project, trouble: Trouble) {
    let fixes = Workshop::default().check(project.document(), 0.0);
    assert_eq!(troubles(project), [trouble]);
    project.edit(fixes[0].edit.clone().unwrap()).unwrap();
    assert_eq!(troubles(project), []);
}

/// Whether every edge is of two triangles, once each way.
fn is_closed(corners: &[[usize; 3]]) -> bool {
    let mut edges = HashMap::new();
    for [a, b, c] in corners {
        for edge in [[a, b], [b, c], [c, a]] {
            *edges.entry(edge).or_insert(0) += 1;
        }
    }
    edges
        .iter()
        .all(|([a, b], count)| edges.get(&[*b, *a]) == Some(count))
}

#[test]
fn every_shape_is_closed_and_as_large_as_it_says() {
    let forms = sketches().into_iter();
    let forms = forms.map(|s| Shape::Made(Arc::new(Form::new(s).unwrap())));
    let plain = [Shape::Cube, Shape::Sphere, Shape::Cylinder];
    for shape in plain.into_iter().chain(forms) {
        let cube = Cube {
            shape: shape.clone(),
            position: Vec3::new(0.0, 0.5, 0.0),
            scale: Vec3::new(2.0, 1.0, 3.0),
            ..Cube::default()
        };
        let solid = solid(&cube).unwrap_or_else(|| panic!("{shape:?} has a gap"));
        let size = DVec3::new(20.0, 10.0, 30.0);
        let [low, high] = bounds(&solid);
        assert_eq!(low.y, 0.0, "{shape:?}");
        assert!((high - low).abs_diff_eq(size, 1e-3), "{shape:?}");
        // All of it is inside out, or some of it, when this is off.
        let share = solid.volume() / (size.x * size.y * size.z);
        assert!((0.3..=1.0).contains(&share), "{shape:?}: {share}");
    }
}

#[test]
fn a_hole_goes_through_what_it_touches_or_only_what_it_is_attached_to() {
    let sheet = |x| put(Shape::Cube, SHEET, Vec3::new(x, 2.0, 0.0));
    let through = Vec3::new(10.0, 20.0, 10.0);
    let whole = SHEET.element_product();
    // Half of it is over each.
    let (mut project, ids) = bed(vec![
        sheet(-20.0),
        sheet(20.0),
        hole(put(Shape::Cube, through, Vec3::Y * 5.0)),
    ]);
    assert!((volume(&project) - (2.0 * whole - 400.0)).abs() < 0.01);
    project
        .edit(Edit::Attach {
            id: ids[2],
            to: Some(ids[0]),
            frame: 0,
        })
        .unwrap();
    // The other one goes on through it then.
    assert!((volume(&project) - (2.0 * whole - 200.0)).abs() < 0.01);
    project.edit(Edit::SetHole(ids[2], false)).unwrap();
    assert!(volume(&project) > 2.0 * whole);
}

#[test]
fn what_is_shown_has_the_hole_and_can_be_looked_through() {
    let (project, ids) = bed(vec![
        put(Shape::Cube, SHEET, Vec3::Y * 2.0),
        hole(put(
            Shape::Cylinder,
            Vec3::new(10.0, 20.0, 10.0),
            Vec3::Y * 2.0,
        )),
    ]);
    let mut shop = Workshop::default();
    let mut shown = |holes| {
        let mut scene = project.document().scene(0.0, Default::default());
        shop.show(&mut scene, project.document(), 0.0, holes);
        scene
    };
    let scene = shown(true);
    let down = |x: f32| scene.cubes[0].hit(Vec3::new(x, 5.0, 0.0), Vec3::NEG_Y);
    assert!(down(0.0).is_none());
    assert!((down(1.0).unwrap().2 - 4.6).abs() < 1e-4);
    // Nothing but the hole was cut again.
    let Shape::Made(form) = &scene.cubes[0].shape else {
        panic!("it is as it was");
    };
    let Shape::Made(again) = &shown(false).cubes[0].shape else {
        panic!("it is as it was");
    };
    assert!(Arc::ptr_eq(form, again));
    // The hole is round, so what is beside each other in it goes on without an edge.
    for vertex in &form.mesh().vertices {
        let at = vertex.at * SHEET;
        let across = at.with_y(0.0);
        if across.length() < 5.1 && vertex.normal.y.abs() < 0.5 {
            let inward = -across.normalize();
            let normal = (vertex.normal / SHEET).normalize();
            assert!(normal.dot(inward) > 0.999, "{at} has {normal}");
        }
    }
    let _ = ids;
}

#[test]
fn what_stands_on_the_bed_has_no_trouble() {
    let sheet = put(Shape::Cube, SHEET, Vec3::Y * 2.0);
    let post = put(Shape::Cube, Vec3::splat(10.0), Vec3::Y * 9.0);
    let (project, _) = bed(vec![sheet, post]);
    assert_eq!(troubles(&project), []);
    // It is only for something to print.
    let mut plain = project.document().clone();
    let mut other = Project::new(plain.clone());
    other.edit(Edit::SetPrinter(None)).unwrap();
    plain = other.document().clone();
    assert_eq!(Workshop::default().check(&plain, 0.0), []);
}

#[test]
fn nothing_solid_is_a_trouble() {
    assert_eq!(troubles(&bed(vec![]).0), [Trouble::Empty]);
    let only = hole(put(Shape::Cube, SHEET, Vec3::Y * 2.0));
    assert_eq!(troubles(&bed(vec![only.clone()]).0), [Trouble::Empty]);
    let mut all = only.clone();
    all.hole = false;
    let (project, _) = bed(vec![all, only]);
    assert_eq!(troubles(&project), [Trouble::Empty, Trouble::Gone]);
    assert!(Workshop::default().print(project.document(), 0.0).is_none());
    let sheet = Object::new(Shape::Plane, "Sheet", Color::WHITE);
    let (project, _) = bed(vec![sheet]);
    assert_eq!(troubles(&project), [Trouble::Empty, Trouble::Unprintable]);
}

#[test]
fn what_hangs_in_the_air_is_put_down_with_its_holes() {
    let up = |object: Object| {
        let at = object.position.at(0.0);
        object.at(at + Vec3::Y * 3.0)
    };
    let sheet = put(Shape::Cube, SHEET, Vec3::Y * 2.0);
    let through = hole(put(Shape::Cube, Vec3::splat(10.0), Vec3::Y * 2.0));
    let beside = put(Shape::Cube, SHEET, Vec3::new(60.0, 2.0, 0.0));
    let (mut project, ids) = bed(vec![up(sheet), up(through), beside]);
    let before = volume(&project);
    let fixes = Workshop::default().check(project.document(), 0.0);
    // It hangs over too, but not once it is down.
    assert_eq!(fixes[0].about, [ids[0]]);
    fix(&mut project, Trouble::Floating);
    assert!((volume(&project) - before).abs() < 0.01);
    // Through the bed is no better.
    let deep = put(Shape::Cube, SHEET, Vec3::NEG_Y * 9.0);
    fix(&mut bed(vec![deep]).0, Trouble::Floating);
}

#[test]
fn what_is_inside_of_something_is_a_part_of_it() {
    let large = put(Shape::Cube, Vec3::splat(40.0), Vec3::Y * 20.0);
    let small = put(Shape::Cube, Vec3::splat(5.0), Vec3::Y * 20.0);
    assert_eq!(troubles(&bed(vec![large, small]).0), []);
}

#[test]
fn what_is_off_the_bed_goes_back_on() {
    let far = |x: f32, z: f32| put(Shape::Cube, SHEET, Vec3::new(x, 2.0, z));
    fix(&mut bed(vec![far(105.0, 0.0)]).0, Trouble::OffBed);
    // These are further apart than the bed is wide, and then in rows.
    let row = (0..12).map(|at| far(at as f32 * 50.0, 0.0)).collect();
    fix(&mut bed(row).0, Trouble::OffBed);
    let many = (0..40).map(|at| far(at as f32 * 50.0, 0.0)).collect();
    assert_eq!(troubles(&bed(many).0), [Trouble::Crowded]);
}

#[test]
fn what_is_too_large_can_be_made_smaller() {
    let long = put(Shape::Cube, Vec3::new(400.0, 40.0, 40.0), Vec3::Y * 20.0);
    fix(&mut bed(vec![long]).0, Trouble::Large);
}

#[test]
fn what_is_thin_or_hangs_over_is_found() {
    let sheet = put(Shape::Cube, Vec3::new(40.0, 0.5, 40.0), Vec3::Y * 0.25);
    assert_eq!(troubles(&bed(vec![sheet]).0), [Trouble::Thin]);
    let post = put(
        Shape::Cube,
        Vec3::new(10.0, 40.0, 10.0),
        Vec3::Y * 20.0,
    );
    let roof = put(Shape::Cube, Vec3::new(60.0, 5.0, 60.0), Vec3::Y * 42.5);
    let (project, ids) = bed(vec![post, roof]);
    let fixes = Workshop::default().check(project.document(), 0.0);
    assert_eq!(fixes.len(), 1);
    assert_eq!((fixes[0].trouble, &fixes[0].about), (Trouble::Steep, &ids));
}

#[test]
fn a_file_is_closed_and_two_colours_never_share_a_place() {
    let mut post = put(Shape::Cylinder, Vec3::splat(10.0), Vec3::Y * 5.0);
    post.color = Color::BLACK;
    let sheet = put(Shape::Cube, SHEET, Vec3::Y * 2.0);
    let beside = put(Shape::Sphere, SHEET, Vec3::new(60.0, 2.0, 0.0));
    let (project, _) = bed(vec![sheet, post, beside]);
    let print = Workshop::default()
        .print(project.document(), 0.0)
        .unwrap();
    assert_eq!(print.colors(), 2);
    assert!((print.size()[1] - 10.0).abs() < 1e-3);
    // Added up from the corner of the bed.
    let volume = |body: &file::Body| {
        assert!(is_closed(&body.corners));
        let all = body.corners.iter().map(|corners| {
            let [a, b, c] = corners.map(|v| body.places[v]);
            a.dot(b.cross(c)) / 6.0
        });
        all.sum::<f64>()
    };
    let parts: f64 = print.things.iter().flatten().map(volume).sum();
    assert_eq!(print.things.len(), 2);
    assert!((parts - volume(&print.all)).abs() < 0.01);
    assert!((parts / 1000.0 - f64::from(print.volume())).abs() < 1e-4);

    let stl = print.to_stl();
    let count = u32::from_le_bytes(stl[80..84].try_into().unwrap());
    assert_eq!(stl.len(), 84 + 50 * count as usize);
    // For a look at them in another program.
    if let Some(folder) = std::env::var_os("PRINTS") {
        let folder = std::path::Path::new(&folder);
        std::fs::write(folder.join("test.stl"), stl).unwrap();
        std::fs::write(folder.join("test.3mf"), print.to_3mf()).unwrap();
    }
}

#[test]
fn a_file_of_a_scene_has_its_printer_and_holes() {
    let (mut project, _) = bed(vec![hole(put(Shape::Cube, SHEET, Vec3::Y))]);
    let text = project.document().to_json();
    assert_eq!(&Document::from_json(&text).unwrap(), project.document());
    let small = Printer {
        high: 1.0,
        ..Printer::default()
    };
    assert!(project.edit(Edit::SetPrinter(Some(small))).is_err());
    let wrong = text.replace("250.0", "1.0");
    assert_ne!(wrong, text);
    assert!(Document::from_json(&wrong).is_err());
}
