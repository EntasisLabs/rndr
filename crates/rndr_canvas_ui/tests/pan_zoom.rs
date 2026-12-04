//! How the canvas view pans, zooms and glides: wheel, primary-key wheel,
//! camera glides and their cancellation, and reduced motion.
use rndr_canvas::*;
use rndr_canvas_ui::editor::CanvasEditor;
use rndr_canvas_ui::view::{self, CanvasView};
use rndr_core::{Input, Layout, Pointer, Rect, SurfaceSlot, Time, World};
use std::sync::Arc;
use std::time::Duration;

fn world() -> World {
    let store = Arc::new(MemoryStore::new());
    store
        .create(CreateRequest {
            id: "doc".into(),
            title: "Doc".into(),
            scene: Scene::default(),
        })
        .unwrap();
    let mut world = World::new();
    let slot = world.spawn((Layout::column(), SurfaceSlot { id: 7 }));
    world.insert(
        slot,
        Rect {
            x: 100.0,
            y: 50.0,
            w: 600.0,
            h: 400.0,
        },
    );
    let editor = CanvasEditor::open(store, "doc").unwrap();
    view::install(&mut world, CanvasView::new(editor, 7));
    world
}

/// One frame at `seconds` with the pointer at `at` (window points).
fn frame(world: &mut World, seconds: f64, at: [f32; 2], scroll: [f32; 2], primary: bool) {
    world.insert_resource(Time {
        now: Duration::from_secs_f64(seconds),
        ..Time::default()
    });
    world.insert_resource(Input {
        pointer: Pointer {
            position: at,
            ..Pointer::default()
        },
        scroll,
        // The primary modifier is Command on macOS and Control elsewhere.
        ctrl: primary,
        super_key: primary,
        ..Input::default()
    });
    view::take_wheel(world);
    view::update(world);
}

fn camera(world: &World) -> Camera {
    world.resource::<CanvasView>().unwrap().editor.camera
}

#[test]
fn the_wheel_pans_and_with_the_primary_key_zooms_about_the_pointer() {
    let mut world = world();
    frame(&mut world, 0.0, [300.0, 200.0], [5.0, 40.0], false);
    let c = camera(&world);
    assert_eq!((c.pan_x, c.pan_y, c.zoom), (5.0, 40.0, 1.0));
    // The scene point under the pointer stays under it as it zooms.
    let pointer = Vec2::new(200.0, 150.0); // window (300, 200) in the slot
    let before = c.view_to_scene(pointer);
    frame(&mut world, 0.1, [300.0, 200.0], [0.0, 20.0], true);
    let c = camera(&world);
    assert!((c.zoom - 0.2f64.exp()).abs() < 1e-9, "{c:?}");
    let after = c.view_to_scene(pointer);
    assert!(before.distance(after) < 1e-9, "{before:?} {after:?}");
}

#[test]
fn a_glide_eases_to_its_target_and_stops() {
    let mut world = world();
    let to = Camera {
        pan_x: 200.0,
        pan_y: -100.0,
        zoom: 2.0,
    };
    frame(&mut world, 1.0, [0.0, 0.0], [0.0, 0.0], false);
    world.resource_mut::<CanvasView>().unwrap().glide_to(to);
    frame(&mut world, 1.0, [0.0, 0.0], [0.0, 0.0], false);
    assert!(world.resource::<CanvasView>().unwrap().gliding());
    frame(&mut world, 1.125, [0.0, 0.0], [0.0, 0.0], false);
    let mid = camera(&world);
    assert!(mid.zoom > 1.0 && mid.zoom < 2.0, "on its way: {mid:?}");
    frame(&mut world, 1.3, [0.0, 0.0], [0.0, 0.0], false);
    assert_eq!(camera(&world), to);
    assert!(!world.resource::<CanvasView>().unwrap().gliding());
}

#[test]
fn the_wheel_stops_a_glide_where_it_is() {
    let mut world = world();
    frame(&mut world, 1.0, [300.0, 200.0], [0.0, 0.0], false);
    world
        .resource_mut::<CanvasView>()
        .unwrap()
        .glide_to(Camera {
            pan_x: 400.0,
            pan_y: 0.0,
            zoom: 1.0,
        });
    frame(&mut world, 1.0, [300.0, 200.0], [0.0, 0.0], false);
    frame(&mut world, 1.1, [300.0, 200.0], [0.0, 0.0], false);
    let held = camera(&world);
    frame(&mut world, 1.15, [300.0, 200.0], [0.0, 10.0], false);
    assert!(!world.resource::<CanvasView>().unwrap().gliding());
    let c = camera(&world);
    assert_eq!((c.pan_x, c.pan_y), (held.pan_x, held.pan_y + 10.0));
    frame(&mut world, 1.5, [300.0, 200.0], [0.0, 0.0], false);
    assert_eq!(camera(&world).pan_x, held.pan_x, "stayed where it stopped");
}

#[test]
fn under_reduced_motion_a_glide_jumps() {
    let mut world = world();
    world.insert_resource(rndr_core::motion::MotionSettings {
        reduced_motion: true,
        ..Default::default()
    });
    let to = Camera {
        pan_x: 50.0,
        pan_y: 60.0,
        zoom: 1.5,
    };
    world.resource_mut::<CanvasView>().unwrap().glide_to(to);
    frame(&mut world, 0.0, [0.0, 0.0], [0.0, 0.0], false);
    assert_eq!(camera(&world), to);
    assert!(!world.resource::<CanvasView>().unwrap().gliding());
}

#[test]
fn the_wheel_outside_the_canvas_is_left_alone() {
    let mut world = world();
    frame(&mut world, 0.0, [20.0, 20.0], [0.0, 40.0], false);
    assert_eq!(camera(&world), Camera::default());
    assert_eq!(world.resource::<Input>().unwrap().scroll, [0.0, 40.0]);
}
