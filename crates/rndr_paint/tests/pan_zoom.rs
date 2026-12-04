//! A pan-and-zoom surface on its own: the camera, the wheel, capture,
//! controls laid above the slot, and glides.
use rndr_core::{Input, Layout, Pointer, Rect, SurfaceSlot, Time, World};
use rndr_paint::pan_zoom::{covered, glide_at, Camera, PanZoom};
use std::time::Duration;

fn close(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9
}

#[test]
fn the_camera_maps_both_ways_and_zooms_about_an_anchor() {
    let c = Camera {
        pan_x: 30.0,
        pan_y: -10.0,
        zoom: 2.0,
    };
    let p = [7.0, 9.0];
    assert!(close(c.view_to_content(c.content_to_view(p)), p));
    let anchor = [120.0, 80.0];
    let under = c.view_to_content(anchor);
    let z = c.zoom_at(anchor, 3.0);
    assert_eq!(z.zoom, 3.0);
    assert!(
        close(z.view_to_content(anchor), under),
        "the anchor holds still"
    );
    assert_eq!(c.zoom_at(anchor, 1e6).zoom, Camera::MAX_ZOOM);
    assert_eq!(c.zoom_at(anchor, 0.0).zoom, Camera::MIN_ZOOM);
    assert_eq!(c.affine().m, [2.0, 0.0, 0.0, 2.0, 30.0, -10.0]);
    let [x, y, w, h] = c.visible([200.0, 100.0], 0.0);
    assert!(close([x, y], c.view_to_content([0.0, 0.0])));
    assert!(close([w, h], [100.0, 50.0]));
}

#[test]
fn a_glide_eases_and_zooms_evenly() {
    let from = Camera::default();
    let to = Camera {
        pan_x: 100.0,
        pan_y: 0.0,
        zoom: 4.0,
    };
    assert_eq!(glide_at(from, to, 0.0), from);
    assert_eq!(glide_at(from, to, 1.0), to);
    // Halfway in time is halfway on a log scale: 1 to 4 passes 2.
    assert!((glide_at(from, to, 0.5).zoom - 2.0).abs() < 1e-9);
}

/// A world with a 600×400 slot at (100, 50).
fn world() -> World {
    let mut world = World::new();
    let slot = world.spawn((Layout::column(), SurfaceSlot { id: 3 }));
    world.insert(
        slot,
        Rect {
            x: 100.0,
            y: 50.0,
            w: 600.0,
            h: 400.0,
        },
    );
    world
}

fn input(world: &mut World, at: [f32; 2], pressed: bool, down: bool, scroll: [f32; 2]) {
    world.insert_resource(Input {
        pointer: Pointer {
            position: at,
            pressed,
            down,
            released: !down && !pressed,
            ..Pointer::default()
        },
        scroll,
        ..Input::default()
    });
}

#[test]
fn the_wheel_pans_and_the_primary_key_zooms_about_the_pointer() {
    let mut world = world();
    let mut surface = PanZoom::new(3);
    input(&mut world, [300.0, 200.0], false, false, [4.0, 30.0]);
    surface.take_wheel(&mut world);
    assert_eq!(
        world.resource::<Input>().unwrap().scroll,
        [0.0, 0.0],
        "claimed"
    );
    let frame = surface.update(&mut world, Camera::default()).unwrap();
    assert_eq!((frame.camera.pan_x, frame.camera.pan_y), (4.0, 30.0));
    assert!(frame.moved);
    assert_eq!(frame.pointer, Some([200.0, 150.0]), "relative to the slot");
    // With the primary key (Control or Command), zoom about the pointer.
    world.insert_resource(Input {
        pointer: Pointer {
            position: [300.0, 200.0],
            ..Pointer::default()
        },
        scroll: [0.0, 20.0],
        ctrl: true,
        super_key: true,
        ..Input::default()
    });
    let before = frame.camera.view_to_content([200.0, 150.0]);
    let frame = surface.update(&mut world, frame.camera).unwrap();
    assert!((frame.camera.zoom - 0.2f64.exp()).abs() < 1e-9);
    assert!(close(frame.camera.view_to_content([200.0, 150.0]), before));
}

#[test]
fn the_wheel_and_pointer_off_the_surface_are_left_alone() {
    let mut world = world();
    let mut surface = PanZoom::new(3);
    input(&mut world, [20.0, 20.0], false, false, [0.0, 30.0]);
    let frame = surface.update(&mut world, Camera::default()).unwrap();
    assert_eq!(frame.camera, Camera::default());
    assert_eq!(frame.pointer, None);
    assert!(!frame.moved);
    assert_eq!(world.resource::<Input>().unwrap().scroll, [0.0, 30.0]);
}

#[test]
fn controls_laid_over_the_surface_keep_the_wheel_and_pointer() {
    let mut world = world();
    let slot = rndr_paint::pan_zoom::slot_entity(&world, 3).unwrap();
    // A toolbar painted above the slot: a later root covering part of it.
    world.insert(slot, rndr_core::Layer(0));
    let toolbar = world.spawn((Layout::column(), rndr_core::Layer(1)));
    world.insert(
        toolbar,
        Rect {
            x: 120.0,
            y: 60.0,
            w: 100.0,
            h: 40.0,
        },
    );
    assert!(covered(&world, 3, [150.0, 80.0]));
    assert!(!covered(&world, 3, [400.0, 300.0]));
    let mut surface = PanZoom::new(3);
    input(&mut world, [150.0, 80.0], false, false, [0.0, 30.0]);
    let frame = surface.update(&mut world, Camera::default()).unwrap();
    assert_eq!(frame.camera, Camera::default());
    assert_eq!(frame.pointer, None);
}

#[test]
fn a_press_on_the_surface_holds_the_pointer_until_released() {
    let mut world = world();
    let mut surface = PanZoom::new(3);
    input(&mut world, [300.0, 200.0], true, true, [0.0, 0.0]);
    surface.update(&mut world, Camera::default());
    assert!(surface.captured());
    // Dragged off the edge, the pointer still counts.
    input(&mut world, [900.0, 700.0], false, true, [0.0, 0.0]);
    let frame = surface.update(&mut world, Camera::default()).unwrap();
    assert_eq!(frame.pointer, Some([800.0, 650.0]));
    input(&mut world, [900.0, 700.0], false, false, [0.0, 0.0]);
    surface.update(&mut world, Camera::default());
    assert!(!surface.captured());
    // A press elsewhere does not capture, even if it is dragged on.
    input(&mut world, [20.0, 20.0], true, true, [0.0, 0.0]);
    surface.update(&mut world, Camera::default());
    input(&mut world, [300.0, 200.0], false, true, [0.0, 0.0]);
    surface.update(&mut world, Camera::default());
    assert!(!surface.captured());
}

fn at(world: &mut World, seconds: f64) {
    world.insert_resource(Time {
        now: Duration::from_secs_f64(seconds),
        ..Time::default()
    });
}

#[test]
fn a_glide_runs_on_the_frame_clock_and_a_press_stops_it() {
    let mut world = world();
    let mut surface = PanZoom::new(3);
    let to = Camera {
        pan_x: 300.0,
        pan_y: 0.0,
        zoom: 1.0,
    };
    surface.glide_to(Camera::default(), to);
    input(&mut world, [20.0, 20.0], false, false, [0.0, 0.0]);
    at(&mut world, 2.0);
    let c = surface
        .update(&mut world, Camera::default())
        .unwrap()
        .camera;
    assert_eq!(c, Camera::default(), "starts where it was");
    at(&mut world, 2.1);
    let c = surface.update(&mut world, c).unwrap().camera;
    assert!(c.pan_x > 0.0 && c.pan_x < 300.0, "{c:?}");
    assert!(surface.gliding());
    // A press on the surface stops it where it is.
    input(&mut world, [300.0, 200.0], true, true, [0.0, 0.0]);
    at(&mut world, 2.15);
    let held = surface.update(&mut world, c).unwrap().camera;
    assert!(!surface.gliding());
    assert_eq!(held, c);
}

#[test]
fn under_reduced_motion_a_glide_jumps() {
    let mut world = world();
    world.insert_resource(rndr_core::motion::MotionSettings {
        reduced_motion: true,
        ..Default::default()
    });
    let mut surface = PanZoom::new(3);
    let to = Camera {
        pan_x: 10.0,
        pan_y: 20.0,
        zoom: 3.0,
    };
    surface.glide_to(Camera::default(), to);
    input(&mut world, [20.0, 20.0], false, false, [0.0, 0.0]);
    let c = surface
        .update(&mut world, Camera::default())
        .unwrap()
        .camera;
    assert_eq!(c, to);
    assert!(!surface.gliding());
}
