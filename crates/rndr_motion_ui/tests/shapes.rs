//! Making shapes, and using them as often as one likes.

use std::sync::Arc;

use rndr_core::Rect;
use rndr_kit::Harness;
use rndr_motion::glam::Vec3;
use rndr_motion::{Document, Form, Make, Object, Property};
use rndr_motion_ui::Editor;

type Ui = Harness<Editor>;

const SHAPES: &str = "middle/scene/library/all";
const BOARD: &str = "middle/center/board";

fn begin() -> Ui {
    let mut ui = Harness::build(Editor::welcome(), (1240.0, 780.0), |_| {});
    rndr_motion_ui::install(ui.app());
    ui.run(&format!(
        "press cards/card/Blank/begin
         press {SHAPES}/sections/section/Shapes"
    ))
    .unwrap();
    ui
}

/// With the board on screen, and a star on it.
fn making() -> Ui {
    let mut ui = begin();
    ui.press(&format!("{SHAPES}/make")).unwrap();
    ui.run("expect middle/center/tools").unwrap();
    ui
}

fn done(ui: &mut Ui) {
    ui.press("bar/right/done").unwrap();
    ui.run("gone bar").unwrap();
}

fn find(ui: &Ui, name: &str) -> Object {
    let mut all = ui.screen().document().objects().iter();
    all.find(|o| o.name == name).expect(name).clone()
}

fn form(ui: &Ui, name: &str) -> Arc<Form> {
    find(ui, name).form().expect("it was made").clone()
}

fn kept(ui: &Ui) -> Vec<String> {
    let kept = ui.screen().document().kept().iter();
    kept.map(|kept| kept.name.clone()).collect()
}

/// Where a place of the sketch is on the board, which shows all of what is `wide` and
/// `high` with its underside at 0.
fn on_board(ui: &mut Ui, [wide, high]: [f32; 2], at: [f32; 2]) -> [f32; 2] {
    let world = ui.app().world();
    let board = rndr_kit::entity::<Editor>(world, BOARD).unwrap();
    let all = *world.get::<Rect>(board).unwrap();
    let times = all.w.min(all.h) * 0.5 / (wide.max(high) * 0.5 * 1.35);
    [
        all.w * 0.5 + at[0] * times,
        all.h * 0.5 - (at[1] - high * 0.5) * times,
    ]
}

/// Pull along places of the sketch.
fn pull(ui: &mut Ui, size: [f32; 2], places: &[[f32; 2]]) {
    let points: Vec<String> = places
        .iter()
        .map(|at| on_board(ui, size, *at))
        .map(|[x, y]| format!("{x},{y}"))
        .collect();
    ui.run(&format!("drag {BOARD} {}", points.join(" ")))
        .unwrap();
}

fn square() -> Ui {
    let mut ui = making();
    ui.press("middle/options/start/rows/0/stencil/Square/begin")
        .unwrap();
    ui
}

#[test]
fn a_new_shape_lands_in_the_scene_and_in_the_library_as_one_step() {
    let mut ui = making();
    done(&mut ui);
    assert_eq!(kept(&ui), ["Star"]);
    let star = find(&ui, "Star");
    let bounds = ui.screen().document().bounds(&[star.id()], 0.0).unwrap();
    assert!((bounds[0].y - 0.1).abs() < 1e-3, "it stands on the floor");
    // It is selected, and can be put in again.
    ui.run("expect middle/inspector/object/shape").unwrap();
    let tile = format!("{SHAPES}/own/rows/0/thing/0/tile");
    ui.press(&format!("{tile}/add")).unwrap();
    assert_eq!(form(&ui, "Star 2"), form(&ui, "Star"));
    assert_ne!(
        find(&ui, "Star 2").track(Property::Position),
        star.track(Property::Position)
    );
    ui.press("toolbar/undo").unwrap();
    ui.press("toolbar/undo").unwrap();
    assert!(kept(&ui).is_empty());
    assert_eq!(ui.screen().document().objects().len(), 1);
    ui.press("toolbar/redo").unwrap();
    assert_eq!(kept(&ui), ["Star"]);
}

#[test]
fn corners_and_sides_can_be_pulled_and_taken_out() {
    let mut ui = square();
    let size = [1.0, 1.0];
    // The top right corner.
    pull(&mut ui, size, &[[0.5, 1.0], [0.6, 0.9], [0.3, 0.8]]);
    // The bottom gets a corner where it is pulled.
    pull(&mut ui, size, &[[0.1, 0.0], [0.1, 0.1], [0.1, 0.2]]);
    ui.run("expect middle/options/corner/remove Remove this corner")
        .unwrap();
    done(&mut ui);
    let made = form(&ui, "Square");
    let near = |at: [f32; 2]| {
        let mut all = made.sketch().outline.iter();
        all.any(|c| (c.at[0] - at[0]).hypot(c.at[1] - at[1]) < 1e-3)
    };
    assert_eq!(made.sketch().outline.len(), 5);
    assert!(near([0.3, 0.8]) && near([0.1, 0.2]), "{made:?}");

    ui.press("middle/inspector/object/shape").unwrap();
    pull(&mut ui, size, &[[0.1, 0.2], [0.1, 0.2]]);
    ui.press("middle/options/corner/remove").unwrap();
    ui.press("bar/undo").unwrap();
    ui.press("bar/redo").unwrap();
    done(&mut ui);
    assert_eq!(form(&ui, "Square").sketch().outline.len(), 4);
}

#[test]
fn a_hole_is_cut_and_one_outside_is_refused_until_it_is_back() {
    let mut ui = square();
    let size = [1.0, 1.0];
    ui.press("middle/center/tools/tool/Round hole").unwrap();
    pull(&mut ui, size, &[[0.0, 0.5], [0.1, 0.5], [0.2, 0.5]]);
    // It is moved out, where it can't be.
    pull(&mut ui, size, &[[0.0, 0.5], [0.4, 0.5], [0.6, 0.5]]);
    ui.run("expect bar/message/note Its lines can't cross")
        .unwrap();
    assert!(ui.press("bar/right/done").is_err() || kept(&ui).is_empty());
    ui.press("bar/undo").unwrap();
    done(&mut ui);
    let made = form(&ui, "Square");
    let [hole] = made.sketch().holes.as_slice() else {
        panic!("{made:?}");
    };
    assert!(hole.iter().all(|c| c.round == 1.0));
    assert!((hole[1].at[0] - 0.2).abs() < 1e-3);
}

#[test]
fn a_line_drawn_by_hand_or_by_clicks_becomes_the_outline() {
    let mut ui = making();
    let size = [0.952, 0.905];
    ui.press("middle/center/tools/tool/Draw").unwrap();
    let ring: Vec<[f32; 2]> = (0..=60)
        .map(|at| at as f32 / 60.0 * std::f32::consts::TAU)
        .map(|turn| [turn.cos() * 0.4, 0.45 + turn.sin() * 0.4])
        .collect();
    pull(&mut ui, size, &ring);
    done(&mut ui);
    let made = form(&ui, "Shape");
    assert!(made.sketch().outline.len() < 30, "{made:?}");
    assert!((made.size() - Vec3::new(0.8, 0.8, 0.3)).abs().max_element() < 0.03);

    ui.press(&format!("{SHAPES}/make")).unwrap();
    ui.press("middle/center/tools/tool/Draw").unwrap();
    for at in [[-0.4, 0.0], [0.4, 0.0], [0.0, 0.8]] {
        pull(&mut ui, size, &[at, at]);
    }
    ui.run("expect bar/message/note Click the first corner")
        .unwrap();
    // Back on the first.
    pull(&mut ui, size, &[[-0.4, 0.0], [-0.4, 0.0]]);
    done(&mut ui);
    assert_eq!(form(&ui, "Shape 2").sketch().outline.len(), 3);
}

#[test]
fn half_of_something_is_spun_and_escape_only_gives_up_what_is_being_drawn() {
    let mut ui = making();
    ui.press("middle/options/make/how/Spin it round").unwrap();
    ui.press("middle/center/tools/tool/Draw").unwrap();
    pull(&mut ui, [0.9, 1.0], &[[0.3, 0.2], [0.3, 0.2]]);
    ui.run(
        "key Escape
         key Escape
         key Escape
         type bar/name a
         key ctrl+a
         type bar/name Pot",
    )
    .unwrap();
    done(&mut ui);
    let made = form(&ui, "Pot");
    assert_eq!(made.sketch().make, Make::Spun);
    assert!((made.size().x - made.size().z).abs() < 0.01);
    assert_eq!(kept(&ui), ["Pot"]);
}

#[test]
fn a_change_is_everywhere_and_as_a_new_one_only_there() {
    let mut ui = making();
    done(&mut ui);
    let tile = format!("{SHAPES}/own/rows/0/thing/0");
    ui.press(&format!("{tile}/tile/add")).unwrap();
    let old = form(&ui, "Star");
    ui.press(&format!("{tile}/does/change")).unwrap();
    ui.press("middle/options/start/rows/1/stencil/Heart/begin")
        .unwrap();
    done(&mut ui);
    let heart = form(&ui, "Star");
    assert_ne!(heart, old);
    assert_eq!(form(&ui, "Star 2"), heart);
    assert_eq!(ui.screen().document().kept()[0].form(), Some(&heart));

    ui.press(&format!("{tile}/does/change")).unwrap();
    ui.press("middle/options/make/how/Lay it flat").unwrap();
    ui.press("bar/right/as_new").unwrap();
    assert_eq!(kept(&ui).len(), 2);
    assert_eq!(form(&ui, "Star"), heart);

    // Without it in the library, those in the scene stay.
    ui.press(&format!("{tile}/does/forget")).unwrap();
    assert_eq!(kept(&ui).len(), 1);
    assert_eq!(form(&ui, "Star"), heart);
    // Cancel leaves everything as it was.
    let before = ui.screen().document().clone();
    ui.press(&format!("{SHAPES}/make")).unwrap();
    ui.press("bar/leave").unwrap();
    ui.run("gone bar").unwrap();
    assert_eq!(*ui.screen().document(), before);
}

#[test]
fn several_things_are_one_in_the_library_and_in_the_file() {
    let mut ui = begin();
    for thing in ["Cube", "Sphere", "Cylinder"] {
        ui.press(&format!("{SHAPES}/rows/0/thing/{thing}/tile/add"))
            .unwrap();
    }
    ui.run(
        "key ctrl+a
         type middle/inspector/object/keep/name/value a
         key ctrl+a
         type middle/inspector/object/keep/name/value House
         press middle/inspector/object/keep/keep",
    )
    .unwrap();
    assert_eq!(kept(&ui), ["House"]);
    let count = ui.screen().document().objects().len();
    let tile = format!("{SHAPES}/own/rows/0/thing/0/tile");
    ui.press(&format!("{tile}/add")).unwrap();
    let document = ui.screen().document();
    assert_eq!(document.objects().len(), count * 2);
    // All of it moves as one.
    let house = find(&ui, "House");
    let tops = document.objects().iter().skip(count);
    let tops: Vec<&Object> = tops.filter(|o| o.parent().is_none()).collect();
    assert_eq!(tops.len(), 1);
    assert_eq!(tops[0].id(), house.id());

    // Pulled into the view, it is there once more.
    ui.run("wait 500").unwrap();
    let world = ui.app().world();
    let rect = |path: &str| {
        let entity = rndr_kit::entity::<Editor>(world, path).unwrap();
        *world.get::<Rect>(entity).unwrap()
    };
    let (from, view) = (
        rect(&format!("{tile}/picture")),
        rect("middle/center/viewport"),
    );
    let to = [
        view.x + view.w * 0.5 - from.x,
        view.y + view.h * 0.7 - from.y,
    ];
    ui.run(&format!(
        "drag {tile}/picture 10,10 60,60 {},{} {},{}",
        to[0], to[1], to[0], to[1]
    ))
    .unwrap();
    assert_eq!(ui.screen().document().objects().len(), count * 3);

    let text = ui.screen().document().to_json();
    let again = Document::from_json(&text).unwrap();
    assert_eq!(again.kept(), ui.screen().document().kept());
    assert!(again.to_play().kept().is_empty());
}
