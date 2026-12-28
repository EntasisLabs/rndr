//! Views in an application: input, focus, accessibility and data changes,
//! driven through the same schedules a window drives.

use rndr_core::motion::MotionSettings;
use rndr_core::{
    access_tree, set_parent, try_apply_access, Absolute, AccessCommand, AccessCommandResult,
    AccessOverlay, Color, EffectSlot, Entity, Focus, GenericInteraction, Hidden, Input, KeyEvent,
    Layout, Modifiers, NamedKey, Pointer, PointerButton, Rect, Schedule, Sim, Size, Viewport,
    World,
};
use rndr_space::{
    Camera, Level, Point, Route, Scene, Shell, Space, SpacePlugin, SpaceView, Strand, Tag,
};
use std::time::Duration;

fn point(id: &str, at: [f32; 3]) -> Point {
    Point::at(id, at).named(id.to_uppercase())
}

fn open(points: impl IntoIterator<Item = Point>) -> (Scene, Route) {
    let scene = Scene::new([], points).unwrap();
    (scene, Route::open(Camera::new([0.0; 3], 3.0)))
}

fn abc() -> (Scene, Route) {
    open([
        point("a", [-0.6, 0.0, 0.0]),
        point("b", [0.0, 0.0, 0.0]),
        point("c", [0.6, 0.0, 0.0]),
    ])
}

fn orb() -> (Scene, Route) {
    let scene = Scene::new(
        [Strand::new(
            "s",
            [[-0.6, 0.0, 0.0], [0.0; 3], [0.6, 0.0, 0.0]],
        )],
        [
            Point::on("lamp", "s", 1.0).named("Lamp").beacon(),
            Point::on("note", "s", 1.4).named("Note"),
        ],
    )
    .unwrap()
    .with_shell(Shell::default());
    let route = Route::through(Camera::new([0.0; 3], 3.67), Camera::new([0.0; 3], 0.9));
    (scene, route)
}

struct App {
    sim: Sim,
    stage: Entity,
}

impl App {
    fn new(scale: f32) -> Self {
        let mut sim = Sim::new();
        sim.app.add_plugin(GenericInteraction);
        sim.app.add_plugin(SpacePlugin);
        let mut viewport = Viewport::new(1000.0, 600.0);
        viewport.scale = scale;
        sim.world().insert_resource(viewport);
        sim.world().insert_resource(Input::default());
        let stage = sim.world().spawn((Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::row()
        },));
        Self { sim, stage }
    }

    /// A view `left` points in from the window's edge, `width` wide, with 50
    /// points above it.
    fn view(&mut self, (scene, route): (Scene, Route), left: f32, width: f32) -> Space {
        let world = self.sim.world();
        let space = SpaceView::spawn(world, "View", scene, route);
        let at = Absolute {
            left: Some(left),
            top: Some(50.0),
            ..Absolute::default()
        };
        world.insert(space.view, at);
        let layout = Layout {
            width: Size::Px(width),
            height: Size::Px(500.0),
            ..Layout::column()
        };
        world.insert(space.view, layout);
        set_parent(world, space.view, self.stage);
        self.run(3);
        space
    }

    fn one(scene: (Scene, Route)) -> (Self, Space) {
        let mut app = Self::new(1.0);
        let space = app.view(scene, 100.0, 800.0);
        (app, space)
    }

    fn frame(&mut self, input: Input) {
        self.sim.world().insert_resource(input);
        self.sim.advance(Duration::from_millis(16));
        self.sim.update();
        // As the window runner leaves it: edges gone, position kept.
        if let Some(input) = self.sim.world().resource_mut::<Input>() {
            let position = input.pointer.position;
            *input = Input::default();
            input.pointer.position = position;
        }
    }

    fn run(&mut self, frames: usize) {
        for _ in 0..frames {
            self.frame_as_is();
        }
    }

    fn frame_as_is(&mut self) {
        self.sim.advance(Duration::from_millis(16));
        self.sim.update();
    }

    fn settle(&mut self) {
        self.run(120);
    }

    fn pointer(&mut self, at: [f32; 2], pressed: bool, down: bool, released: bool) {
        self.frame(Input {
            pointer: Pointer {
                position: at,
                pressed,
                down,
                released,
                button: PointerButton::Left,
                press_at: pressed.then_some(at),
                ..Pointer::default()
            },
            ..Input::default()
        });
    }

    fn click(&mut self, at: [f32; 2]) {
        self.pointer(at, true, true, false);
        self.pointer(at, false, false, true);
    }

    fn wheel(&mut self, at: [f32; 2], points: f32) {
        let mut input = Input::default();
        input.pointer.position = at;
        input.scroll = [0.0, points];
        self.frame(input);
    }

    fn key(&mut self, key: NamedKey) {
        let mut input = Input::default();
        input.keys.push(KeyEvent::named(key, Modifiers::default()));
        self.frame(input);
    }

    fn world(&mut self) -> &mut World {
        self.sim.world()
    }

    fn get(&mut self, space: Space) -> &mut SpaceView {
        self.sim.world().get_mut::<SpaceView>(space.view).unwrap()
    }

    /// Where a point is in the window.
    fn at(&mut self, space: Space, id: &str) -> [f32; 2] {
        let rect = *self.world().get::<Rect>(space.surface).unwrap();
        let at = self.get(space).frame().unwrap().point(id).unwrap().at;
        [rect.x + at[0], rect.y + at[1]]
    }

    fn animated(&mut self, space: Space) -> bool {
        self.world().get::<EffectSlot>(space.view).unwrap().animated
    }

    fn focused(&mut self, space: Space) -> Option<String> {
        match self.get(space).travel.level() {
            Level::Focused(id) => Some(id.to_string()),
            _ => None,
        }
    }
}

#[test]
fn an_offset_slot_is_pointed_at_in_logical_points_at_any_scale() {
    for scale in [1.0, 2.0] {
        let mut app = App::new(scale);
        let space = app.view(abc(), 150.0, 700.0);
        let rect = *app.world().get::<Rect>(space.surface).unwrap();
        assert_eq!(
            [rect.x, rect.y, rect.w, rect.h],
            [150.0, 50.0, 700.0, 500.0]
        );
        assert_eq!(app.get(space).frame().unwrap().size(), [700.0, 500.0]);
        for id in ["a", "b", "c"] {
            let at = app.at(space, id);
            app.pointer(at, false, false, false);
            assert_eq!(app.get(space).hovered().unwrap(), id, "at {scale}×");
        }
        // Forgetting the offset would put the pointer back on a point.
        let [x, y] = app.at(space, "a");
        app.pointer([x - 150.0, y - 50.0], false, false, false);
        assert_eq!(app.get(space).hovered(), None);
    }
}

#[test]
fn a_click_flies_to_a_point_and_escape_comes_back() {
    let (mut app, space) = App::one(abc());
    let at = app.at(space, "c");
    app.click(at);
    assert_eq!(app.get(space).take_chosen(), ["c"]);
    assert!(app.get(space).take_chosen().is_empty());
    app.settle();
    assert_eq!(app.focused(space).as_deref(), Some("c"));
    let [x, y] = app.at(space, "c");
    assert!(
        (x - 500.0).abs() < 1.0 && (y - 300.0).abs() < 1.0,
        "centered"
    );
    app.key(NamedKey::Escape);
    app.settle();
    assert_eq!(app.focused(space), None);
    assert_eq!(app.at(space, "c"), at, "back exactly where it was");
}

#[test]
fn an_orb_is_entered_by_clicking_anywhere_and_left_a_level_at_a_time() {
    let (mut app, space) = App::one(orb());
    // On the beacon, which shows through but can't be chosen from outside.
    let at = app.at(space, "lamp");
    app.click(at);
    assert_eq!(app.get(space).travel.level(), Level::Inside);
    assert!(app.get(space).take_chosen().is_empty());
    app.settle();
    let at = app.at(space, "note");
    app.click(at);
    app.settle();
    assert_eq!(app.focused(space).as_deref(), Some("note"));
    app.click([150.0, 100.0]);
    app.settle();
    assert_eq!(app.get(space).travel.level(), Level::Inside);
    app.click([150.0, 100.0]);
    app.settle();
    assert_eq!(app.get(space).travel.level(), Level::Outside);
    assert_eq!(app.get(space).travel.depth(), 0.0);
}

#[test]
fn a_drag_that_returns_to_where_it_began_is_not_a_click() {
    let (mut app, space) = App::one(abc());
    let at = app.at(space, "b");
    let yaw = |app: &mut App| app.get(space).travel.camera().yaw;
    let before = yaw(&mut app);
    app.pointer(at, true, true, false);
    app.pointer([at[0] + 60.0, at[1]], false, true, false);
    assert!(yaw(&mut app) < before, "the front follows the hand");
    app.pointer(at, false, true, false);
    app.pointer(at, false, false, true);
    assert!((yaw(&mut app) - before).abs() < 1e-5);
    assert!(app.get(space).take_chosen().is_empty());
    // A press and release in one frame, having moved, is a drag too.
    app.frame(Input {
        pointer: Pointer {
            position: [at[0] + 40.0, at[1]],
            press_at: Some(at),
            pressed: true,
            released: true,
            ..Pointer::default()
        },
        ..Input::default()
    });
    assert!(app.get(space).take_chosen().is_empty());
    // A little shake is still a click.
    app.pointer(at, true, true, false);
    app.pointer([at[0] + 2.0, at[1]], false, false, true);
    assert_eq!(app.get(space).take_chosen(), ["b"]);
}

#[test]
fn only_the_primary_button_chooses() {
    let (mut app, space) = App::one(abc());
    let at = app.at(space, "b");
    app.frame(Input {
        pointer: Pointer {
            position: at,
            pressed: true,
            released: true,
            button: PointerButton::Right,
            ..Pointer::default()
        },
        ..Input::default()
    });
    assert!(app.get(space).take_chosen().is_empty());
}

#[test]
fn two_views_share_nothing() {
    let mut app = App::new(1.0);
    let left = app.view(abc(), 0.0, 480.0);
    let right = app.view(abc(), 520.0, 480.0);
    let slots = [left, right].map(|s| app.get(s).slot());
    assert_ne!(slots[0], slots[1]);

    app.wheel([700.0, 300.0], -180.0);
    app.settle();
    assert_eq!(app.get(left).travel.depth(), 0.0);
    assert_eq!(app.get(right).travel.depth(), 0.5);

    let at = app.at(left, "a");
    app.click(at);
    app.settle();
    assert_eq!(app.focused(left).as_deref(), Some("a"));
    assert_eq!(app.focused(right), None);
    assert!(app.get(right).take_chosen().is_empty());
    assert_ne!(
        app.get(left).travel.camera(),
        app.get(right).travel.camera()
    );
    // Keys go to the one with focus, which the click gave to the left.
    let world = app.world();
    assert_eq!(
        world.resource::<Focus>().unwrap().entity,
        Some(left.surface)
    );
    app.key(NamedKey::Escape);
    app.settle();
    assert_eq!(app.focused(left), None);
    assert_eq!(app.get(right).travel.depth(), 0.5);

    // A drag that leaves for the other view stays with the first.
    app.pointer([240.0, 500.0], true, true, false);
    let still = app.get(right).travel.camera();
    app.pointer([760.0, 500.0], false, true, false);
    assert_eq!(app.get(right).travel.camera(), still);
    assert_eq!(app.get(right).hovered(), None);
}

#[test]
fn something_laid_over_a_view_keeps_its_own_input() {
    let (mut app, space) = App::one(abc());
    let at = app.at(space, "b");
    let world = app.sim.world();
    let card = world.spawn((
        Layout {
            width: Size::Px(200.0),
            height: Size::Px(120.0),
            ..Layout::column()
        },
        Absolute {
            left: Some(at[0] - 100.0),
            top: Some(at[1] - 60.0),
            ..Absolute::default()
        },
        Color::BLACK,
    ));
    set_parent(world, card, app.stage);
    app.run(2);
    app.click(at);
    app.wheel(at, -200.0);
    app.settle();
    assert!(app.get(space).take_chosen().is_empty());
    assert_eq!(app.get(space).travel.depth(), 0.0);
    assert_eq!(app.get(space).hovered(), None);
    // The wheel it didn't take is still there for whoever is under it.
    app.world().insert(card, Hidden);
    app.click(at);
    assert_eq!(app.get(space).take_chosen(), ["b"]);
}

#[test]
fn changed_data_keeps_ids_and_drops_what_is_gone() {
    let (mut app, space) = App::one(abc());
    app.get(space).choose("b");
    app.settle();
    // Reordered: still on b, wherever it is in the list, and still there.
    let camera = app.get(space).travel.camera();
    let (scene, _) = open([
        point("c", [0.6, 0.0, 0.0]),
        point("b", [0.0, 0.0, 0.0]),
        point("a", [-0.6, 0.0, 0.0]),
    ]);
    app.get(space).set_scene(scene);
    app.settle();
    assert_eq!(app.focused(space).as_deref(), Some("b"));
    assert_eq!(app.get(space).travel.camera(), camera);
    // Gone: let go, with its unread choice, and nothing in its place.
    let (scene, _) = open([point("c", [0.6, 0.0, 0.0]), point("d", [0.0; 3])]);
    app.get(space).set_scene(scene);
    assert!(app.get(space).take_chosen().is_empty());
    assert_eq!(app.get(space).cursor(), None);
    assert!(!app.get(space).choose("b"));
    app.settle();
    assert_eq!(app.focused(space), None);
    assert!(app.get(space).travel.focus().is_none());
}

#[test]
fn a_press_never_lands_on_what_replaced_its_point() {
    let (mut app, space) = App::one(abc());
    let at = app.at(space, "b");
    app.pointer(at, true, true, false);
    let (scene, _) = open([point("other", [0.0; 3])]);
    app.get(space).set_scene(scene);
    app.pointer(at, false, false, true);
    assert!(app.get(space).take_chosen().is_empty());
    assert_eq!(app.focused(space), None);
    // Nor on what another scene shows there.
    let at = app.at(space, "other");
    app.pointer(at, true, true, false);
    let (scene, route) = abc();
    app.get(space).show(scene, route);
    app.pointer(at, false, false, true);
    assert!(app.get(space).take_chosen().is_empty());
}

#[test]
fn the_keyboard_travels_and_chooses() {
    let (mut app, space) = App::one(orb());
    app.world().insert_resource(Focus {
        entity: Some(space.surface),
    });
    let yaw = app.get(space).travel.camera().yaw;
    app.key(NamedKey::ArrowLeft);
    assert_ne!(app.get(space).travel.camera().yaw, yaw);
    app.key(NamedKey::Enter);
    app.settle();
    assert_eq!(app.get(space).travel.level(), Level::Inside);
    app.key(NamedKey::ArrowRight);
    assert_eq!(app.get(space).cursor().unwrap(), "lamp");
    app.key(NamedKey::ArrowRight);
    assert_eq!(app.get(space).cursor().unwrap(), "note");
    app.key(NamedKey::Enter);
    app.settle();
    assert_eq!(app.focused(space).as_deref(), Some("note"));
    app.key(NamedKey::ArrowUp);
    app.settle();
    app.key(NamedKey::Escape);
    app.settle();
    assert_eq!(app.get(space).travel.depth(), 0.0);
    app.key(NamedKey::Space);
    assert!(app.get(space).travel.paused());
}

#[test]
fn assistive_technology_reads_points_and_chooses_through_the_same_path() {
    let (mut app, space) = App::one(abc());
    let ids: Vec<(u64, String)> = app
        .world()
        .get::<AccessOverlay>(space.surface)
        .unwrap()
        .nodes
        .iter()
        .map(|n| (n.id, n.name.clone()))
        .collect();
    let names: Vec<&str> = ids.iter().map(|(_, n)| n.as_str()).collect();
    assert_eq!(names, ["A", "B", "C"]);
    let tree = access_tree(app.world());
    let group = tree
        .nodes
        .iter()
        .find(|n| n.id == rndr_core::access_id(space.surface))
        .unwrap();
    assert_eq!(group.name, "View");

    let click = AccessCommand::ActivateOverlay {
        entity: space.surface,
        node: ids[2].0,
    };
    assert_eq!(
        try_apply_access(app.world(), click.clone()),
        AccessCommandResult::Applied
    );
    assert_eq!(app.get(space).take_chosen(), ["c"]);
    app.settle();
    assert_eq!(app.focused(space).as_deref(), Some("c"));
    // Queued for a point that has since left.
    let (scene, _) = open([point("a", [0.0; 3])]);
    app.get(space).set_scene(scene);
    app.run(2);
    assert_ne!(
        try_apply_access(app.world(), click),
        AccessCommandResult::Applied
    );
    assert!(app.get(space).take_chosen().is_empty());
}

#[test]
fn frames_stop_when_nothing_moves() {
    // Points alone have nothing that sways.
    let (mut app, space) = App::one(abc());
    app.settle();
    assert!(!app.animated(space));
    app.get(space).choose("a");
    app.run(1);
    assert!(app.animated(space));
    app.settle();
    assert!(!app.animated(space));

    // A shell sways until it is paused.
    let (mut app, space) = App::one(orb());
    app.settle();
    assert!(app.animated(space));
    assert!(rndr_core::effects_animating(app.world()));
    app.world().insert(space.view, Hidden);
    app.run(2);
    assert!(!rndr_core::effects_animating(app.world()), "hidden");
    app.world().remove::<Hidden>(space.view);
    app.get(space).travel.set_paused(true);
    app.run(3);
    assert!(!app.animated(space));
    // But not mid-flight.
    app.get(space).travel.enter();
    app.run(1);
    assert!(app.animated(space));
    app.settle();
    assert!(!app.animated(space));
}

#[test]
fn reduced_motion_jumps_and_stays_still() {
    let (mut app, space) = App::one(orb());
    app.world().insert_resource(MotionSettings {
        reduced_motion: true,
        ..MotionSettings::default()
    });
    app.run(3);
    assert!(!app.animated(space));
    app.get(space).choose("note");
    app.run(1);
    assert_eq!(app.get(space).travel.focus().unwrap().1, 1.0);
    assert!(
        app.animated(space),
        "one more frame, for the host to see it"
    );
    app.run(2);
    assert!(!app.animated(space));
    let phase = |app: &mut App| app.get(space).frame().unwrap().shot().phase;
    let before = phase(&mut app);
    app.run(10);
    assert_eq!(phase(&mut app), before);
}

#[test]
fn labels_keep_apart_stay_inside_and_choose_their_point() {
    let (mut app, space) = App::one(open([
        point("a", [0.0, 0.0, 0.0]),
        point("b", [0.05, 0.02, 0.0]),
        point("edge", [2.25, 0.0, 0.0]),
        point("behind", [0.0, 0.0, 9.0]),
    ]));
    let tags = ["a", "b", "edge", "behind", "nobody"]
        .map(|id| Tag::new(id, [120.0, 30.0]).toward([1.0, 0.0]));
    app.settle();
    let clear = Rect {
        x: 0.0,
        y: 0.0,
        w: 800.0,
        h: 200.0,
    };
    let placed = app.get(space).place_labels(&tags, &[clear]);
    assert_eq!(placed.len(), 5);
    assert!(placed[3].is_none() && placed[4].is_none());
    let shown: Vec<Rect> = placed.iter().flatten().copied().collect();
    assert!(shown.len() >= 2);
    for (n, a) in shown.iter().enumerate() {
        assert!(a.x >= 0.0 && a.x + a.w <= 800.0 && a.y >= 199.0 && a.y + a.h <= 500.0);
        for b in &shown[n + 1..] {
            assert!(
                a.x + a.w <= b.x + 1.0
                    || b.x + b.w <= a.x + 1.0
                    || a.y + a.h <= b.y + 1.0
                    || b.y + b.h <= a.y + 1.0,
                "{a:?} over {b:?}"
            );
        }
    }
    // The far corner of the label, out of reach of the point itself.
    let edge = placed[2].unwrap();
    let at = app.at(space, "edge");
    let corner = [100.0 + edge.x + 4.0, 50.0 + edge.y + 4.0];
    assert!((corner[0] - at[0]).abs() > 40.0);
    app.click(corner);
    assert_eq!(app.get(space).take_chosen(), ["edge"]);
}

#[test]
fn a_host_system_sees_its_change_the_same_frame() {
    struct Asked(Space);
    let (mut app, space) = App::one(abc());
    app.settle();
    app.world().insert_resource(Asked(space));
    app.sim.app.add_system(Schedule::Update, |world| {
        let space = world.resource::<Asked>().unwrap().0;
        if let Some(view) = world.get_mut::<SpaceView>(space.view) {
            view.choose("a");
        }
    });
    app.run(1);
    assert!(app.get(space).travel.focus().unwrap().1 > 0.0);
}

#[test]
fn a_label_that_starts_to_move_gets_the_frames_to_finish() {
    struct Shown(Space, [f32; 2]);
    let (mut app, space) = App::one(abc());
    app.world().insert_resource(Shown(space, [1.0, 0.0]));
    app.sim.app.add_system(Schedule::Layout, |world| {
        let &Shown(space, side) = world.resource::<Shown>().unwrap();
        let tag = Tag::new("a", [60.0, 20.0]).toward(side);
        if let Some(view) = world.get_mut::<SpaceView>(space.view) {
            view.place_labels(&[tag], &[]);
        }
    });
    app.settle();
    assert!(!app.animated(space));
    // Decided after the view has updated, when nothing else is changing.
    app.world().insert_resource(Shown(space, [-1.0, 0.0]));
    app.sim.advance(Duration::from_millis(16));
    rndr_paint::frame(&mut app.sim.app);
    assert!(app.animated(space));
    app.settle();
    assert!(!app.animated(space));
}

#[test]
fn a_despawned_view_leaves_nothing_behind() {
    let (mut app, space) = App::one(abc());
    let slot = app.get(space).slot();
    rndr_core::despawn(app.world(), space.view);
    app.run(1);
    let registry = app
        .world()
        .resource::<rndr_paint::CanvasRegistry>()
        .unwrap();
    assert!(registry.get(slot).is_none());
}
