//! Making shapes, and using them as often as one likes.

use std::path::PathBuf;
use std::sync::Arc;

use rndr_core::{Input, Rect};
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
        "press cards/row/1/card/Blank/begin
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

fn has(ui: &Ui, name: &str) -> bool {
    let mut all = ui.screen().document().objects().iter();
    all.any(|o| o.name == name)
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
        let mut all = made.sketch().unwrap().outline.iter();
        all.any(|c| (c.at[0] - at[0]).hypot(c.at[1] - at[1]) < 1e-3)
    };
    assert_eq!(made.sketch().unwrap().outline.len(), 5);
    assert!(near([0.3, 0.8]) && near([0.1, 0.2]), "{made:?}");

    ui.press("middle/inspector/object/shape").unwrap();
    pull(&mut ui, size, &[[0.1, 0.2], [0.1, 0.2]]);
    ui.press("middle/options/corner/remove").unwrap();
    ui.press("bar/undo").unwrap();
    ui.press("bar/redo").unwrap();
    done(&mut ui);
    assert_eq!(form(&ui, "Square").sketch().unwrap().outline.len(), 4);
}

#[test]
fn a_corner_that_is_held_can_be_taken_out() {
    let mut ui = square();
    let at = [[-0.5, 1.0], [-0.45, 0.95]].map(|at| on_board(&mut ui, [1.0, 1.0], at));
    let world = ui.app().world();
    let board = rndr_kit::entity::<Editor>(world, BOARD).unwrap();
    let all = *world.get::<Rect>(board).unwrap();
    let mut pointer = |at: [f32; 2], pressed: bool, down: bool| {
        let world = ui.app().world_mut();
        let input = world.resource_mut::<Input>().unwrap();
        input.pointer.position = [all.x + at[0], all.y + at[1]];
        input.pointer.press_at = Some(input.pointer.position);
        (input.pointer.pressed, input.pointer.down) = (pressed, down);
        input.pointer.released = !down;
        ui.frame();
        if pressed {
            ui.key("delete").unwrap();
        }
    };
    pointer(at[0], true, true);
    pointer(at[1], false, true);
    pointer(at[0], false, true);
    pointer(at[0], false, false);
    done(&mut ui);
    assert_eq!(form(&ui, "Square").sketch().unwrap().outline.len(), 3);
}

#[test]
fn a_change_that_cant_be_made_leaves_the_drawing_there() {
    let mut ui = square();
    done(&mut ui);
    // As large as anything can be, so it can't get any wider.
    let wide = "middle/inspector/property/Size/set/axes/axis/X/value";
    ui.type_text(wide, "").unwrap();
    ui.key("mod+a").unwrap();
    ui.type_text(wide, "10000").unwrap();
    ui.key("enter").unwrap();
    let before = ui.screen().document().clone();
    assert_eq!(find(&ui, "Square").scale.at(0.0).x, 10_000.0);
    ui.press("middle/inspector/object/shape").unwrap();
    pull(&mut ui, [1.0, 1.0], &[[0.5, 1.0], [0.6, 1.0], [0.65, 1.0]]);
    ui.press("bar/right/done").unwrap();
    ui.run("expect bar/message/note Scale must be").unwrap();
    assert_eq!(ui.screen().document(), &before);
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
    let [hole] = made.sketch().unwrap().holes.as_slice() else {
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
    assert!(made.sketch().unwrap().outline.len() < 30, "{made:?}");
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
    assert_eq!(form(&ui, "Shape 2").sketch().unwrap().outline.len(), 3);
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
         key mod+a
         type bar/name Pot",
    )
    .unwrap();
    done(&mut ui);
    let made = form(&ui, "Pot");
    assert_eq!(made.sketch().unwrap().make, Make::Spun);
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
        "key mod+a
         type middle/inspector/object/keep/name/value a
         key mod+a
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

/// A file of someone's own in a new folder, which goes away after the test.
struct Mine(PathBuf);

impl Mine {
    fn new(name: &str) -> Self {
        let name = format!("rndr-motion-own-{name}-{}", std::process::id());
        Self(std::env::temp_dir().join(name))
    }

    fn file(&self) -> PathBuf {
        self.0.join("deep/my-shapes.json")
    }

    /// A new scene in a window of its own.
    fn scene(&self) -> Ui {
        self.show(Editor::welcome(), true)
    }

    fn show(&self, editor: Editor, starts: bool) -> Ui {
        let editor = editor.with_own_shapes(&self.file());
        let mut ui = Harness::build(editor, (1240.0, 780.0), |_| {});
        rndr_motion_ui::install(ui.app());
        if starts {
            ui.press("cards/row/1/card/Blank/begin").unwrap();
        }
        ui.press(&format!("{SHAPES}/sections/section/Shapes"))
            .unwrap();
        ui
    }

    /// What is in the file.
    fn names(&self) -> Vec<String> {
        let text = std::fs::read_to_string(self.file()).unwrap();
        let own = Document::from_json(&text).unwrap();
        own.kept().iter().map(|kept| kept.name.clone()).collect()
    }

    fn thickness(&self, index: usize) -> f32 {
        let text = std::fs::read_to_string(self.file()).unwrap();
        let own = Document::from_json(&text).unwrap();
        own.kept()[index].form().unwrap().sketch().unwrap().thick
    }
}

impl Drop for Mine {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn make_star(ui: &mut Ui) {
    ui.press(&format!("{SHAPES}/make")).unwrap();
    done(ui);
}

fn own(index: usize) -> String {
    format!("{SHAPES}/own/rows/0/thing/{index}")
}

#[test]
fn a_shape_is_there_in_the_next_scene_too() {
    let mine = Mine::new("next");
    make_star(&mut mine.scene());
    assert_eq!(mine.names(), ["Star"]);

    let mut ui = mine.scene();
    assert!(kept(&ui).is_empty(), "it isn't in this scene yet");
    ui.press(&format!("{}/tile/add", own(0))).unwrap();
    assert_eq!(kept(&ui), ["Star"], "whoever gets the scene has it");
    find(&ui, "Star");
    ui.run(&format!("expect {}\ngone {}", own(0), own(1)))
        .unwrap();
    ui.run("key mod+z").unwrap();
    assert!(!has(&ui, "Star"));
    assert_eq!(mine.names(), ["Star"], "undoing its use leaves it there");

    // Another one gets a name of its own, though this scene has no other.
    make_star(&mut ui);
    assert_eq!(kept(&ui), ["Star 2"]);
    assert_eq!(mine.names(), ["Star", "Star 2"]);
    ui.run("key mod+z").unwrap();
    assert_eq!(mine.names(), ["Star"]);
    ui.run("key mod+shift+z").unwrap();
    assert_eq!(mine.names(), ["Star", "Star 2"]);
}

#[test]
fn pulling_one_in_from_another_scene_is_one_step() {
    let mine = Mine::new("pull");
    make_star(&mut mine.scene());
    let mut ui = mine.scene();
    ui.run("wait 500").unwrap();
    let world = ui.app().world();
    let rect = |path: &str| {
        let entity = rndr_kit::entity::<Editor>(world, path).unwrap();
        *world.get::<Rect>(entity).unwrap()
    };
    let (tile, view) = (
        rect(&format!("{}/tile/picture", own(0))),
        rect("middle/center/viewport"),
    );
    let to = [
        view.x + view.w * 0.5 - tile.x,
        view.y + view.h * 0.6 - tile.y,
    ];
    let near = [to[0] - 20.0, to[1]];
    ui.run(&format!(
        "drag {}/tile/picture 20,20 {},{} {},{}",
        own(0),
        near[0],
        near[1],
        to[0],
        to[1]
    ))
    .unwrap();
    find(&ui, "Star");
    assert_eq!(kept(&ui), ["Star"]);
    ui.run("key mod+z").unwrap();
    assert!(!has(&ui, "Star"));
    assert!(kept(&ui).is_empty());
    assert_eq!(mine.names(), ["Star"]);
}

#[test]
fn changing_and_throwing_out_reach_every_scene_and_can_be_undone() {
    let mine = Mine::new("change");
    make_star(&mut mine.scene());
    let was = mine.thickness(0);

    let mut ui = mine.scene();
    ui.press(&format!("{}/does/change", own(0))).unwrap();
    ui.run("drag middle/options/thick/slider 20,8 120,8")
        .unwrap();
    ui.run("type bar/name  B").unwrap();
    done(&mut ui);
    let now = mine.thickness(0);
    assert_ne!(now, was);
    assert_eq!(mine.names(), ["Star B"]);
    ui.run("key mod+z").unwrap();
    assert_eq!(mine.names(), ["Star"]);
    assert_eq!(mine.thickness(0), was);
    ui.run(&format!("expect {}\ngone {}", own(0), own(1)))
        .unwrap();

    ui.press(&format!("{}/does/forget", own(0))).unwrap();
    assert!(mine.names().is_empty());
    ui.run(&format!("gone {SHAPES}/own")).unwrap();
    ui.run("key mod+z").unwrap();
    assert_eq!(mine.names(), ["Star"]);
    ui.run("key mod+z").unwrap();
    assert_eq!(mine.names(), ["Star"], "it was there before this scene");
}

#[test]
fn the_shapes_in_a_scene_of_someone_else_leave_ones_own_alone() {
    let mine = Mine::new("other");
    let mut friend = begin();
    make_star(&mut friend);
    let scene = mine.0.join("scene.motion.json");
    std::fs::create_dir_all(&mine.0).unwrap();
    std::fs::write(&scene, friend.screen().document().to_json()).unwrap();

    // One of their own that is called the same, but is thicker.
    let mut ui = mine.scene();
    ui.press(&format!("{SHAPES}/make")).unwrap();
    ui.run("drag middle/options/thick/slider 20,8 120,8")
        .unwrap();
    done(&mut ui);
    let own_one = mine.thickness(0);

    let mut ui = mine.show(Editor::open(&scene).unwrap(), false);
    assert_eq!(kept(&ui), ["Star"]);
    ui.run(&format!("gone {}", own(1))).unwrap();
    ui.press(&format!("{}/does/change", own(0))).unwrap();
    ui.run("drag middle/options/soft/slider 6,8 60,8").unwrap();
    done(&mut ui);
    assert_eq!(mine.names(), ["Star", "Star 2"]);
    assert_eq!(mine.thickness(0), own_one);
    // Changing it again doesn't add another.
    ui.press(&format!("{}/does/change", own(0))).unwrap();
    ui.run("drag middle/options/soft/slider 60,8 30,8").unwrap();
    done(&mut ui);
    assert_eq!(mine.names(), ["Star", "Star 2"]);
}

#[test]
fn saving_a_scene_from_before_puts_its_shapes_with_ones_own() {
    let mine = Mine::new("before");
    let mut old = begin();
    make_star(&mut old);
    let scene = mine.0.join("scene.motion.json");
    std::fs::create_dir_all(&mine.0).unwrap();
    std::fs::write(&scene, old.screen().document().to_json()).unwrap();
    let mut ui = mine.show(Editor::open(&scene).unwrap(), false);
    assert!(!mine.file().exists());
    ui.press(&format!("{SHAPES}/rows/0/thing/Cube/tile/add"))
        .unwrap();
    ui.run("key mod+s").unwrap();
    assert_eq!(mine.names(), ["Star"]);
}

#[test]
fn a_file_that_cant_be_read_is_left_as_it_is() {
    let mine = Mine::new("broken");
    std::fs::create_dir_all(mine.file().parent().unwrap()).unwrap();
    std::fs::write(mine.file(), "not shapes").unwrap();
    let mut ui = mine.scene();
    make_star(&mut ui);
    assert_eq!(kept(&ui), ["Star"], "the scene has it all the same");
    assert_eq!(std::fs::read_to_string(mine.file()).unwrap(), "not shapes");
}

#[test]
fn going_back_asks_before_a_drawing_is_lost() {
    let mut ui = making();
    ui.press("bar/leave").unwrap();
    ui.run("gone bar\nexpect middle/scene").unwrap();

    ui.press(&format!("{SHAPES}/make")).unwrap();
    pull(&mut ui, [1.0, 0.95], &[[0.0, 0.95], [0.0, 1.1]]);
    ui.press("bar/leave").unwrap();
    ui.run("expect leaving").unwrap();
    ui.run("key escape\ngone leaving\nexpect middle/center/board")
        .unwrap();
    ui.press("bar/leave").unwrap();
    ui.press("leaving/stay").unwrap();
    ui.run("gone leaving\nexpect middle/center/board").unwrap();
    ui.press("bar/leave").unwrap();
    ui.press("leaving/leave").unwrap();
    ui.run("gone bar\nexpect middle/scene").unwrap();
    assert!(kept(&ui).is_empty());
}
