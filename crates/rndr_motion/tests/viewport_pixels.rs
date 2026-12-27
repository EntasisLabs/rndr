//! What a viewport puts on screen, read back from a headless export.

use std::sync::Arc;

use rndr_core::{App, Color, EffectSlot, Layout, Rect, Size, Viewport as WindowArea};
use rndr_motion::glam::Vec3;
use rndr_motion::{Cube, Face, FaceCanvas, Light, Scene3d, SharedScene, Viewport};
use rndr_paint::{Canvas, FillRule, Path};
use rndr_render::{Exporter, GpuEffects, RgbaImage};

const SIZE: u32 = 128;
const RED: Color = Color::rgb(1.0, 0.0, 0.0);
const GREEN: Color = Color::rgb(0.0, 1.0, 0.0);
const BLUE: Color = Color::rgb(0.0, 0.0, 1.0);

/// A window showing one scene, and the exporter that draws it.
struct Stage {
    app: App,
    gpu: Exporter,
    scene: SharedScene,
}

impl Stage {
    fn new() -> Self {
        let scene = SharedScene::default();
        *scene.lock().unwrap() = Scene3d {
            // Even light, so a face shows its own colour.
            light: Light {
                intensity: 0.0,
                ambient: 1.25,
                ..Light::default()
            },
            ..Scene3d::default()
        };
        {
            let mut scene = scene.lock().unwrap();
            scene.camera.yaw = 0.0;
            scene.camera.pitch = 0.0;
        }
        let mut app = App::new();
        let world = app.world_mut();
        world.insert_resource(WindowArea::new(SIZE as f32, SIZE as f32));
        let mut effects = GpuEffects::new();
        effects.insert(1, Viewport::new(Arc::clone(&scene)));
        world.insert_resource(effects);
        world.spawn((
            Layout {
                width: Size::Fill,
                height: Size::Fill,
                ..Layout::column()
            },
            EffectSlot::new(1),
        ));
        let gpu = Exporter::new().expect("a graphics adapter");
        Self { app, gpu, scene }
    }

    fn draw(&mut self) -> RgbaImage {
        self.app.update();
        let frame = rndr_paint::frame(&mut self.app);
        self.gpu
            .render_frame(Some(self.app.world()), &frame, SIZE, SIZE, 1.0)
            .unwrap()
    }
}

/// Red on the left half, green on the right, with a blue band at the bottom.
fn canvas() -> FaceCanvas {
    let mut c = Canvas::new();
    let mut fill = |x, y, w, h, color| {
        let rect = Rect { x, y, w, h };
        c.fill(Path::round_rect(rect, 0.0), color, FillRule::NonZero);
    };
    fill(0.0, 0.0, 50.0, 100.0, RED);
    fill(50.0, 0.0, 50.0, 100.0, GREEN);
    fill(0.0, 75.0, 100.0, 25.0, BLUE);
    FaceCanvas::new(c.into_scene(), 100.0, 100.0)
}

fn solid(color: Color) -> FaceCanvas {
    let mut c = Canvas::new();
    let rect = Rect {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
    };
    c.fill(Path::round_rect(rect, 0.0), color, FillRule::NonZero);
    FaceCanvas::new(c.into_scene(), 100.0, 100.0)
}

/// Which channel a pixel is, `None` for clear or mixed.
fn channel(image: &RgbaImage, x: u32, y: u32) -> Option<usize> {
    let at = ((y * image.width + x) * 4) as usize;
    let pixel = &image.rgba[at..at + 4];
    let strong: Vec<usize> = (0..3).filter(|c| pixel[*c] > 200).collect();
    let weak = (0..3).filter(|c| pixel[*c] < 30).count();
    (strong.len() == 1 && weak == 2 && pixel[3] == 255).then(|| strong[0])
}

fn alpha(image: &RgbaImage, x: u32, y: u32) -> u8 {
    image.rgba[((y * image.width + x) * 4 + 3) as usize]
}

#[test]
fn a_canvas_covers_its_face_the_right_way_round() {
    let mut stage = Stage::new();
    let mut cube = Cube::default();
    cube.canvases.insert(Face::Front, canvas());
    stage.scene.lock().unwrap().cubes.push(cube);
    let image = stage.draw();
    assert_eq!(channel(&image, 52, 55), Some(0), "left is red");
    assert_eq!(channel(&image, 76, 55), Some(1), "right is green");
    assert_eq!(channel(&image, 52, 84), Some(2), "bottom is blue");
    assert_eq!(alpha(&image, 3, 3), 0, "nothing beside the cube");
}

#[test]
fn a_replaced_canvas_shows_and_a_removed_one_goes() {
    let mut stage = Stage::new();
    let mut cube = Cube {
        color: BLUE,
        ..Cube::default()
    };
    cube.canvases.insert(Face::Front, solid(RED));
    stage.scene.lock().unwrap().cubes.push(cube);
    assert_eq!(channel(&stage.draw(), 64, 64), Some(0));
    assert_eq!(channel(&stage.draw(), 64, 64), Some(0), "kept unchanged");
    stage.scene.lock().unwrap().cubes[0]
        .canvases
        .insert(Face::Front, solid(GREEN));
    assert_eq!(channel(&stage.draw(), 64, 64), Some(1));
    stage.scene.lock().unwrap().cubes[0].canvases.clear();
    assert_eq!(channel(&stage.draw(), 64, 64), Some(2), "bare cube");
}

#[test]
fn nearer_cubes_hide_farther_ones_in_any_order() {
    let mut stage = Stage::new();
    let near = Cube {
        position: Vec3::Z,
        color: RED,
        ..Cube::default()
    };
    let far = Cube {
        position: -Vec3::Z,
        color: GREEN,
        ..Cube::default()
    };
    for cubes in [vec![near.clone(), far.clone()], vec![far, near]] {
        stage.scene.lock().unwrap().cubes = cubes;
        assert_eq!(channel(&stage.draw(), 64, 64), Some(0));
    }
}

#[test]
fn light_brightens_the_side_it_comes_from() {
    let mut stage = Stage::new();
    stage.scene.lock().unwrap().cubes.push(Cube::default());
    let mut center = |toward| {
        stage.scene.lock().unwrap().light = Light {
            toward,
            ..Light::default()
        };
        let image = stage.draw();
        image.rgba[((64 * SIZE + 64) * 4) as usize]
    };
    let lit = center(Vec3::new(0.3, 0.3, 1.0));
    let unlit = center(Vec3::NEG_Z);
    assert!(lit > unlit + 60, "lit {lit}, unlit {unlit}");
}
