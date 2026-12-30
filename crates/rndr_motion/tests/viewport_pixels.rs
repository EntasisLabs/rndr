//! What a viewport puts on screen, read back from a headless export.

use std::sync::Arc;

use rndr_core::{App, Color, EffectSlot, Layout, Rect, Size, Viewport as WindowArea};
use rndr_motion::glam::{self, EulerRot, Quat, Vec2, Vec3};
use rndr_motion::{
    Corner, Cube, Edit, Face, FaceCanvas, Floor, Form, Hit, Light, Look, Make, Model, OrbitCamera,
    Project, Scene3d, Shape, SharedScene, Sketch, Sky, SkyKind, Spark, Speck, TrackEdit, Viewport,
};
use rndr_paint::{Canvas, FillRule, Path};
use rndr_render::{Exporter, GpuEffects, RgbaImage};

mod person;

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
fn plain_face_runs_keep_instance_offsets_across_paint_and_glass() {
    let mut stage = Stage::new();
    let mut scene = stage.scene.lock().unwrap();
    scene.view_mode = rndr_motion::ViewMode::Unlit;
    for (i, color) in [RED, BLUE, RED, GREEN, BLUE].into_iter().enumerate() {
        let mut cube = Cube {
            position: Vec3::X * (i as f32 - 2.0) * 0.55,
            scale: Vec3::splat(0.4),
            color,
            ..Cube::default()
        };
        if i == 2 {
            cube.canvases.insert(Face::Front, solid(GREEN));
        }
        if i == 3 {
            cube.look.opacity = 0.5;
        }
        scene.cubes.push(cube);
    }
    let screen_x: Vec<_> = scene
        .cubes
        .iter()
        .map(|cube| {
            let point = scene
                .camera
                .view_projection(1.0)
                .project_point3(cube.position);
            ((0.5 + point.x * 0.5) * SIZE as f32) as u32
        })
        .collect();
    drop(scene);

    let frame = stage.draw();
    for (i, expected) in [(0, 0), (1, 2), (2, 1), (4, 2)] {
        assert_eq!(
            channel(&frame, screen_x[i], SIZE / 2),
            Some(expected),
            "cube {i}"
        );
    }
    assert!((120..=135).contains(&alpha(&frame, screen_x[3], SIZE / 2)));
    stage.scene.lock().unwrap().cubes[2].canvases.clear();
    assert_eq!(channel(&stage.draw(), screen_x[2], SIZE / 2), Some(0));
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

fn brightness(image: &RgbaImage, x: u32, y: u32) -> u8 {
    image.rgba[((y * image.width + x) * 4) as usize]
}

#[test]
fn a_caster_outside_the_camera_can_shadow_the_visible_wall() {
    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.light = Light {
            toward: Vec3::new(-1.0, 0.0, 1.0).normalize(),
            ..Default::default()
        };
        scene.cubes.push(Cube {
            position: Vec3::NEG_Z,
            scale: Vec3::new(4., 4., 1.),
            ..Cube::default()
        });
    }
    let open = stage.draw();
    // Outside the left clip plane, but along the light ray from the
    // wall's center at z=-0.5. Camera and shadow masks must differ.
    let mut scene = stage.scene.lock().unwrap();
    let position = Vec3::new(-2., 0., 1.5);
    let nearest_edge = position + Vec3::new(0.25, 0., -0.25);
    assert!(
        scene
            .camera
            .view_projection(1.)
            .project_point3(nearest_edge)
            .x
            < -1.
    );
    scene.cubes.push(Cube {
        position,
        scale: Vec3::splat(0.5),
        ..Default::default()
    });
    drop(scene);
    let shadow = stage.draw();
    assert!(brightness(&shadow, 64, 64) + 60 < brightness(&open, 64, 64));
}

#[test]
fn a_light_in_the_final_uniform_slot_illuminates_then_disappears() {
    use rndr_motion::LocalLight;
    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.light.ambient = 0.;
        scene.cubes.push(Cube::default());
        scene.lights = vec![LocalLight::point(Vec3::X * 20., GREEN, 1., 1.); 31];
    }
    let dark = stage.draw();
    stage
        .scene
        .lock()
        .unwrap()
        .lights
        .push(LocalLight::point(Vec3::Z * 1.5, RED, 4., 4.));
    let lit = stage.draw();
    assert!(pixel(&lit, 64, 64)[0] > pixel(&dark, 64, 64)[0] + 60);
    stage.scene.lock().unwrap().lights.clear();
    assert_eq!(dark.rgba, stage.draw().rgba);
}

#[test]
fn a_cube_shades_the_one_behind_it_and_nothing_else() {
    let mut stage = Stage::new();
    // Seen from the front, lit from the upper left.
    stage.scene.lock().unwrap().light = Light {
        toward: Vec3::new(-1.0, 0.0, 1.0),
        ..Light::default()
    };
    let wall = Cube {
        position: Vec3::new(0.0, 0.0, -1.0),
        scale: Vec3::new(4.0, 4.0, 1.0),
        ..Cube::default()
    };
    stage.scene.lock().unwrap().cubes.push(wall);
    let open = stage.draw();
    let post = Cube {
        position: Vec3::new(-1.0, 0.0, 1.0),
        scale: Vec3::splat(0.4),
        ..Cube::default()
    };
    stage.scene.lock().unwrap().cubes.push(post);
    let shaded = stage.draw();
    // The wall's front is at -0.5, so the shadow lands at x = 0.5.
    let view = rndr_motion::View {
        camera: stage.scene.lock().unwrap().camera,
        size: [SIZE as f32; 2],
    };
    let at = |x, y| {
        let [x, y] = view.project(Vec3::new(x, y, -0.5)).unwrap();
        (x as u32, y as u32)
    };
    let (x, y) = at(0.5, 0.0);
    assert!(brightness(&shaded, x, y) + 60 < brightness(&open, x, y));
    for (x, y) in [at(1.2, 0.0), at(0.5, 0.8), at(0.5, -0.8)] {
        assert_eq!(brightness(&shaded, x, y), brightness(&open, x, y));
    }
}

#[test]
fn a_cube_shades_the_floor_but_not_its_own_lit_sides() {
    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        // Low light, which is the hardest on a surface it skims.
        scene.light = Light {
            toward: Vec3::new(-1.0, 0.3, 0.05),
            ..Light::default()
        };
        scene.floor = Floor::Plain;
        scene.camera.pitch = 0.9;
        scene.camera.target = Vec3::Y * 0.5;
        scene.camera.distance = 6.0;
        scene.cubes.push(Cube {
            position: Vec3::Y * 0.5,
            ..Cube::default()
        });
    }
    // Hard, usual and very soft shadows each sample the map differently.
    for softness in [0.0, 0.02, 0.3] {
        stage.scene.lock().unwrap().light.softness = softness;
        let image = stage.draw();
        let view = rndr_motion::View {
            camera: stage.scene.lock().unwrap().camera,
            size: [SIZE as f32; 2],
        };
        let at = |p: Vec3| view.project(p).unwrap().map(|v| v as u32);
        let [x, y] = at(Vec3::new(1.2, 0.0, 0.1));
        let [across, down] = at(Vec3::new(-1.2, 0.0, 0.1));
        assert!(alpha(&image, x, y) > 80, "{}", alpha(&image, x, y));
        assert!(
            alpha(&image, across, down) < 40,
            "toward the light is clear"
        );

        // Speckles would make neighbours on the top differ.
        let top = |x, z| at(Vec3::new(x, 1.0, z));
        let ([left, back], [right, front]) = (top(-0.4, -0.4), top(0.4, 0.4));
        for y in back..front {
            for x in left..right {
                let step = brightness(&image, x, y).abs_diff(brightness(&image, x + 1, y));
                assert!(step <= 3, "{step} at {x}, {y}");
            }
        }
    }
}

#[test]
fn softness_widens_the_edge_of_a_shadow() {
    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.light.intensity = 0.8;
        scene.light.ambient = 0.25;
        scene.light.toward = Vec3::new(-1.0, 0.0, 1.0);
        scene.cubes = vec![
            Cube {
                position: Vec3::new(0.0, 0.0, -1.0),
                scale: Vec3::new(4.0, 4.0, 1.0),
                ..Cube::default()
            },
            Cube {
                position: Vec3::new(-1.0, 0.0, 1.0),
                scale: Vec3::splat(0.6),
                ..Cube::default()
            },
        ];
    }
    let mut between = |softness| {
        stage.scene.lock().unwrap().light.softness = softness;
        let image = stage.draw();
        let row: Vec<u8> = (70..120).map(|x| brightness(&image, x, 64)).collect();
        let (dark, light) = (*row.iter().min().unwrap(), *row.iter().max().unwrap());
        assert!(dark + 60 < light, "{dark} {light}");
        let part = |v: &&u8| **v > dark + 12 && **v < light - 12;
        row.iter().filter(part).count()
    };
    let (hard, soft) = (between(0.0), between(0.15));
    assert!(hard <= 4 && soft >= hard + 4, "{hard} {soft}");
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

/// What is under the middle of a pixel, when it is under all of the pixel.
fn picked(scene: &Scene3d, x: u32, y: u32) -> Result<Option<Hit>, ()> {
    // The middle first, then all around.
    let hits = [4, 0, 1, 2, 3, 5, 6, 7, 8].map(|i| {
        let [dx, dy] = [i % 3, i / 3].map(|v| v as f32 * 1.2 - 0.7);
        let point = [(x as f32 + dx) / SIZE as f32, (y as f32 + dy) / SIZE as f32];
        scene.pick(point, 1.0)
    });
    let same = |h: &Option<Hit>| h.map(|h| (h.cube, h.face)) == hits[0].map(|h| (h.cube, h.face));
    hits.iter().all(same).then_some(hits[0]).ok_or(())
}

/// How far it is on a canvas from `hit`, in the middle of a pixel, to the next pixel.
fn stretch(scene: &Scene3d, hit: Hit, x: u32, y: u32) -> f32 {
    let next = [[1.5, 0.5], [0.5, 1.5]].map(|[dx, dy]| {
        let point = [(x as f32 + dx) / SIZE as f32, (y as f32 + dy) / SIZE as f32];
        let next = scene.pick(point, 1.0).filter(|next| next.face == hit.face);
        next.map_or(f32::INFINITY, |next| {
            Vec2::from(next.uv).distance(hit.uv.into())
        })
    });
    next[0].max(next[1])
}

/// A ring that is pulled thick, one that lies, and a ball with a thick neck.
fn made() -> [Shape; 3] {
    let square = |half: f32| {
        let all = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
        all.map(|at| Corner::round(at.map(|v: f32| v * half)))
            .to_vec()
    };
    let ring = Sketch {
        outline: square(1.0),
        holes: vec![square(0.3)],
        make: Make::Standing,
        thick: 1.0,
        soft: 0.3,
    };
    let lying = Sketch {
        make: Make::Lying,
        ..ring.clone()
    };
    let neck = [[0.0, -1.0], [1.0, -1.0], [1.0, 0.4], [0.5, 0.4], [0.5, 1.0]];
    let mut outline: Vec<Corner> = neck.map(Corner::round).into();
    outline[0].round = 0.0;
    outline.push(Corner::sharp([0.0, 1.0]));
    let spun = Sketch {
        outline,
        holes: Vec::new(),
        make: Make::Spun,
        ..ring.clone()
    };
    [ring, lying, spun].map(|sketch| Shape::Made(Arc::new(Form::new(sketch).unwrap())))
}

fn squashed(shape: Shape) -> Cube {
    Cube {
        shape,
        rotation: Quat::from_euler(EulerRot::YXZ, 0.4, 0.7, -0.5),
        scale: Vec3::new(1.7, 0.8, 1.1),
        ..Cube::default()
    }
}

#[test]
fn a_click_lands_on_what_is_drawn_there() {
    let mut stage = Stage::new();
    for shape in Shape::ALL.into_iter().chain(made()) {
        let mut seen = [0; 3];
        for yaw in [0.3, 2.4, 4.0] {
            let mut cube = squashed(shape.clone());
            for face in Face::ALL {
                cube.canvases.insert(face, canvas());
            }
            let scene = {
                let mut scene = stage.scene.lock().unwrap();
                scene.cubes = vec![cube];
                scene.camera.yaw = yaw;
                scene.camera.pitch = 0.5 - yaw * 0.3;
                scene.clone()
            };
            let image = stage.draw();
            for y in 0..SIZE {
                for x in 0..SIZE {
                    let Ok(hit) = picked(&scene, x, y) else {
                        continue;
                    };
                    let Some(hit) = hit else {
                        assert_eq!(alpha(&image, x, y), 0, "{shape:?} {x} {y}");
                        continue;
                    };
                    assert_eq!(alpha(&image, x, y), 255, "{shape:?} {x} {y}");
                    // Colours mix where they meet, and at the back of a round
                    // shape the last meets the first. All do at a pole.
                    let [u, v] = hit.uv;
                    let mut edge = (u - 0.5).abs().min(u).min(1.0 - u);
                    // Into a hole it is seen at a slant, where colours mix further.
                    let mut mixes = 0.06;
                    if matches!(&shape, Shape::Made(_)) {
                        mixes = 0.12;
                        // The inside of the hole follows on the outside.
                        edge = edge.min((u - 1.0 / 1.3).abs());
                    }
                    let shown = channel(&image, x, y);
                    let want = match (u < 0.5, v < 0.75) {
                        (_, false) => 2,
                        (true, true) => 0,
                        (false, true) => 1,
                    };
                    let clear = want == 2 || (edge > 0.08 && v > 0.1);
                    // Each GPU has its own way to mix what one pixel stretches over.
                    let apart = (v - 0.75).abs();
                    let clear = clear && edge.min(apart) > stretch(&scene, hit, x, y) * 2.0;
                    if apart > mixes && clear {
                        seen[want] += 1;
                        assert_eq!(shown, Some(want), "{shape:?} {hit:?}");
                    }
                }
            }
        }
        assert!(seen.iter().all(|n| *n > 200), "{shape:?} {seen:?}");
    }
}

/// The way a point on a shape faces, toward the viewer if it has two sides.
fn normal(cube: &Cube, hit: Hit, at: Vec3, eye: Vec3) -> Vec3 {
    let own = cube.model().inverse().transform_point3(at);
    let facing = match (&cube.shape, hit.face) {
        (Shape::Sphere, _) => own,
        (Shape::Cylinder, Face::Front) => Vec3::new(own.x, 0.0, own.z),
        (_, Face::Front) => Vec3::Z,
        (_, Face::Back) => Vec3::NEG_Z,
        (_, Face::Right) => Vec3::X,
        (_, Face::Left) => Vec3::NEG_X,
        (_, Face::Top) => Vec3::Y,
        (_, Face::Bottom) => Vec3::NEG_Y,
    };
    let n = (cube.rotation * (facing / cube.scale)).normalize();
    if cube.shape == Shape::Plane && n.dot(eye - at) < 0.0 {
        return -n;
    }
    n
}

#[test]
fn nothing_shades_itself_and_round_shapes_are_smooth() {
    let mut stage = Stage::new();
    for shape in Shape::ALL {
        for (yaw, pitch) in [(0.5, 0.6), (3.5, -0.7)] {
            // High, skimming, and from below.
            for toward in [
                Vec3::new(-0.6, 0.9, 0.6),
                Vec3::new(-1.0, 0.15, 0.1),
                Vec3::new(0.3, -0.8, -0.4),
            ] {
                for softness in [0.0, 0.02, 0.3] {
                    let scene = {
                        let mut scene = stage.scene.lock().unwrap();
                        scene.cubes = vec![squashed(shape.clone())];
                        scene.camera.yaw = yaw;
                        scene.camera.pitch = pitch;
                        scene.light = Light {
                            toward,
                            softness,
                            ambient: 0.1,
                            intensity: 0.6,
                            ..Light::default()
                        };
                        scene.clone()
                    };
                    let image = stage.draw();
                    let (light, eye) = (toward.normalize(), scene.camera.eye());
                    for y in 0..SIZE {
                        for x in 0..SIZE {
                            let Ok(Some(hit)) = picked(&scene, x, y) else {
                                continue;
                            };
                            let middle = [x, y].map(|v| (v as f32 + 0.5) / SIZE as f32);
                            let at = eye + scene.camera.ray(middle, 1.0).1 * hit.distance;
                            let n = normal(&scene.cubes[0], hit, at, eye);
                            let direct = 0.6 * n.dot(light).max(0.0);
                            let half = (light + (eye - at).normalize()).normalize();
                            // Highlights are for the eye to judge.
                            if direct > 0.0 && n.dot(half) > 0.9 {
                                continue;
                            }
                            let linear = 0.1 * (0.8 + 0.2 * n.y) + direct;
                            let want = 255.0 * (1.055 * linear.powf(1.0 / 2.4) - 0.055);
                            let got = f32::from(brightness(&image, x, y));
                            assert!(
                                (got - want).abs() < 6.0,
                                "{shape:?} {softness} {toward} at {x}, {y}: {got} {want}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn every_shape_casts_its_own_shadow_on_a_plane() {
    let mut stage = Stage::new();
    for shape in Shape::ALL {
        for softness in [0.0, 0.02, 0.3] {
            let scene = {
                let mut scene = stage.scene.lock().unwrap();
                scene.cubes = vec![
                    Cube {
                        shape: Shape::Plane,
                        scale: Vec3::new(6.0, 1.0, 6.0),
                        ..Cube::default()
                    },
                    Cube {
                        shape: shape.clone(),
                        position: Vec3::Y * 0.5,
                        ..Cube::default()
                    },
                ];
                scene.camera.pitch = 0.9;
                scene.camera.distance = 5.0;
                scene.light = Light {
                    toward: Vec3::new(-1.0, 1.0, 0.0),
                    softness,
                    ..Light::default()
                };
                scene.clone()
            };
            let image = stage.draw();
            let view = rndr_motion::View {
                camera: scene.camera,
                size: [SIZE as f32; 2],
            };
            let at = |x, z| {
                let [x, y] = view.project(Vec3::new(x, 0.0, z)).unwrap();
                i32::from(brightness(&image, x as u32, y as u32))
            };
            // The light falls at 45 degrees, so the middle of the shadow is as
            // far along as the shape is high.
            let (shade, open) = (at(0.7, 0.0), at(-1.5, 0.0));
            assert!(shade + 50 < open, "{shape:?} {softness}: {shade} {open}");
            for (x, z) in [(-1.0, 0.0), (0.7, 1.0), (0.7, -1.2), (2.2, 0.0)] {
                assert!((at(x, z) - open).abs() <= 3, "{shape:?} {softness} {x} {z}");
            }
            // Past the corners of the shape's box, but not past the ball.
            if softness < 0.1 {
                let corner = at(0.95, 0.42);
                let round = shape == Shape::Sphere;
                assert_eq!(corner + 50 < open, !round, "{shape:?} {corner}");
            }
        }
    }
}

/// A red person on a floor, bent by bones.
#[test]
fn a_models_skin_shows_where_its_bones_take_it() {
    let mut stage = Stage::new();
    let mut project = Project::default();
    let model = Arc::new(Model::read(person::glb()).unwrap());
    project.add_model(model, "Ann", Vec3::ZERO).unwrap();
    let mut objects = project.document().objects().iter();
    let hand = objects.find(|o| o.name == "LeftHand").unwrap().id();
    let camera = OrbitCamera {
        target: Vec3::Y,
        yaw: 0.0,
        pitch: 0.05,
        ..OrbitCamera::default()
    };
    let mut show = |project: &Project, light: Option<Light>| {
        let scene = project.document().scene(0.0, camera);
        let mut shown = stage.scene.lock().unwrap();
        let light = light.unwrap_or(shown.light);
        *shown = Scene3d {
            light,
            floor: Floor::None,
            ..scene
        };
        drop(shown);
        stage.draw()
    };
    let at = |place: Vec3| {
        let at = camera.view_projection(1.0).project_point3(place);
        [0.5 + at.x / 2.0, 0.5 - at.y / 2.0].map(|v| (v * SIZE as f32) as u32)
    };
    let red = |image: &RgbaImage, [x, y]: [u32; 2]| image.rgba[((y * SIZE + x) * 4) as usize];
    let placed = |project: &Project| project.document().placed(hand, 0.0).unwrap().cube;
    let before = at(placed(&project).position);
    let image = show(&project, None);
    assert!(red(&image, before) > 200);

    let from = placed(&project).position;
    let to = from + Vec3::new(-0.35, 0.35, 0.0);
    let (id, frame) = (hand, 0);
    project
        .edit(Edit::Reach {
            id,
            from,
            to,
            frame,
        })
        .unwrap();
    let after = at(placed(&project).position);
    let image = show(&project, None);
    assert!(red(&image, after) > 200);
    assert!(red(&image, before) < 60);

    // A hand in the way of the light shades the chest.
    let light = Light {
        toward: Vec3::new(0.7, 0.0, 0.7),
        intensity: 1.0,
        ambient: 0.05,
        ..Light::default()
    };
    let chest = Vec3::new(0.0, 1.35, 0.1);
    let lit = red(&show(&project, Some(light)), at(chest));
    let from = placed(&project).position;
    let to = chest + light.toward * 0.35;
    project
        .edit(Edit::Reach {
            id,
            from,
            to,
            frame,
        })
        .unwrap();
    assert!(placed(&project).position.distance(to) < 0.01);
    let shaded = red(&show(&project, Some(light)), at(chest));
    assert!(lit > 180 && shaded < 90, "{lit} {shaded}");
}

/// A face takes its shapes in the picture and the shadow.
#[test]
fn a_shape_moves_the_skin_and_its_shadow() {
    let mut stage = Stage::new();
    let mut project = Project::default();
    let model = Arc::new(Model::read(person::face::glb()).unwrap());
    let ann = project.add_model(model, "Ann", Vec3::ZERO).unwrap();
    let camera = OrbitCamera {
        target: Vec3::new(0.0, 0.9, -0.5),
        yaw: 0.0,
        pitch: 0.3,
        distance: 5.0,
        ..OrbitCamera::default()
    };
    // The light comes from the front and above, so the head shades the floor behind.
    let light = Light {
        toward: Vec3::new(0.0, 1.0, 1.0).normalize(),
        intensity: 1.0,
        ambient: 0.1,
        ..Light::default()
    };
    let mut show = |project: &Project| {
        *stage.scene.lock().unwrap() = Scene3d {
            light,
            floor: Floor::Plain,
            ..project.document().scene(0.0, camera)
        };
        let image = stage.draw();
        let at = |place: Vec3| {
            let at = camera.view_projection(1.0).project_point3(place);
            let [x, y] = [0.5 + at.x / 2.0, 0.5 - at.y / 2.0].map(|v| (v * SIZE as f32) as u32);
            let at = ((y * SIZE + x) * 4) as usize;
            [0, 1, 2, 3].map(|channel| image.rgba[at + channel])
        };
        // Where the left of the head gets, and the floor behind that.
        [
            at(Vec3::new(0.3, 1.65, 0.08)),
            at(Vec3::new(0.3, 0.0, -1.68)),
        ]
    };
    let [skin, floor] = show(&project);
    for weight in [0.0, 1.0, 0.0] {
        let value = Vec3::X * weight;
        let edit = TrackEdit::Set { frame: 0, value };
        let (id, shape) = (ann, 0);
        project.edit(Edit::Morph { id, shape, edit }).unwrap();
        let [now_skin, now_floor] = show(&project);
        if weight == 0.0 {
            assert_eq!([now_skin, now_floor], [skin, floor]);
        } else {
            assert!(skin[0] < 60 && now_skin[0] > 90, "{skin:?} {now_skin:?}");
            assert!(floor[3] + 40 < now_floor[3], "{floor:?} {now_floor:?}");
        }
    }
}

fn pixel(image: &RgbaImage, x: u32, y: u32) -> [i32; 4] {
    let at = ((y * image.width + x) * 4) as usize;
    [0, 1, 2, 3].map(|c| i32::from(image.rgba[at + c]))
}

/// How far apart two colours are.
fn apart(a: [i32; 4], b: [i32; 4]) -> i32 {
    (0..3).map(|c| (a[c] - b[c]).abs()).sum()
}

/// The channels of a colour as they show.
fn shown(color: Color) -> [i32; 4] {
    [color.r, color.g, color.b, 1.0].map(|c| (c * 255.0).round() as i32)
}

#[test]
fn a_sky_fills_the_view_with_a_sun_where_the_light_is() {
    let mut stage = Stage::new();
    stage.scene.lock().unwrap().floor = Floor::Plain;
    let without = stage.draw();
    assert_eq!(alpha(&without, 64, 10), 0);
    let sun = Vec3::new(0.0, 0.35, -1.0);
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.sky = Some(Sky::new(SkyKind::Night));
        scene.light = Light {
            toward: sun,
            intensity: 1.0,
            ..Light::default()
        };
        scene.camera = OrbitCamera::looking(Vec3::Y, Vec3::Y + sun);
    }
    let image = stage.draw();
    assert!((0..SIZE * SIZE).all(|at| alpha(&image, at % SIZE, at / SIZE) == 255));
    let [middle, side] = [(64, 64), (20, 64)].map(|(x, y)| pixel(&image, x, y));
    assert!(middle[..3].iter().all(|c| *c > 230), "{middle:?}");
    assert!(side[..3].iter().all(|c| *c < 130), "{side:?}");

    // Behind the viewer it is the same sky without a sun.
    stage.scene.lock().unwrap().light.toward = -sun;
    let image = stage.draw();
    assert!(pixel(&image, 64, 64)[..3].iter().all(|c| *c < 130));

    // Level, the horizon is in the middle: haze above, and ground below.
    let mut sky = Sky::new(SkyKind::Day);
    sky.fog = 0.0;
    stage.scene.lock().unwrap().sky = Some(sky);
    stage.scene.lock().unwrap().camera = OrbitCamera::looking(Vec3::Y, Vec3::Y - Vec3::Z);
    let image = stage.draw();
    let (haze, ground) = (pixel(&image, 64, 62), pixel(&image, 64, 125));
    assert!(apart(haze, shown(sky.horizon)) < 60, "{haze:?}");
    assert!(ground[1] > ground[2] + 15, "it is green: {ground:?}");
}

#[test]
fn far_things_fade_into_the_fog() {
    let mut stage = Stage::new();
    let sky = Sky::new(SkyKind::Day);
    let mut drawn = |fog, far: f32| {
        {
            let mut scene = stage.scene.lock().unwrap();
            scene.sky = Some(Sky { fog, ..sky });
            scene.light.intensity = 0.0;
            scene.camera = OrbitCamera::looking(Vec3::Y, Vec3::Y - Vec3::Z);
            scene.cubes = vec![Cube {
                position: Vec3::new(0.0, 1.0, -far),
                scale: Vec3::splat(far * 0.3),
                color: RED,
                ..Cube::default()
            }];
        }
        pixel(&stage.draw(), 64, 64)
    };
    let haze = shown(sky.horizon);
    let (near, far) = (drawn(0.5, 4.0), drawn(0.8, 60.0));
    let clear = drawn(0.0, 60.0);
    assert!(apart(near, clear) < 30, "{near:?} {clear:?}");
    assert!(apart(far, haze) < 60, "{far:?} {haze:?}");
    assert!(apart(clear, haze) > 200, "{clear:?} {haze:?}");
}

#[test]
fn what_glows_needs_no_light_and_spills_over() {
    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.light.ambient = 0.0;
        scene.cubes.push(Cube {
            color: Color::rgb(0.2, 0.9, 0.3),
            ..Cube::default()
        });
    }
    let dark = stage.draw();
    assert!(pixel(&dark, 64, 64)[..3].iter().all(|c| *c < 3));
    stage.scene.lock().unwrap().cubes[0].look.glow = 0.8;
    let image = stage.draw();
    let middle = pixel(&image, 64, 64);
    assert!(middle[1] > 220 && middle[1] > middle[0], "{middle:?}");
    // The cube ends before here.
    let beside = pixel(&image, 100, 64);
    assert_eq!(alpha(&dark, 100, 64), 0);
    assert!(beside[1] > 8 && beside[1] > beside[0], "{beside:?}");
    let far = pixel(&image, 126, 64);
    assert!(far[1] < beside[1], "{far:?} {beside:?}");
}

fn see_through(position: Vec3, color: Color, opacity: f32) -> Cube {
    Cube {
        position,
        color,
        look: Look {
            opacity,
            ..Look::default()
        },
        ..Cube::default()
    }
}

#[test]
fn see_through_things_show_what_is_behind_them_in_any_order() {
    let mut stage = Stage::new();
    stage.scene.lock().unwrap().light.ambient = 1.0;
    let wall = see_through(Vec3::Z * -3.0, GREEN, 1.0);
    let back = see_through(Vec3::Z * -1.5, BLUE, 0.5);
    let front = see_through(Vec3::ZERO, RED, 0.5);
    let mut images = Vec::new();
    for order in [[0, 1, 2], [2, 1, 0], [1, 2, 0]] {
        let all = [&wall, &back, &front];
        stage.scene.lock().unwrap().cubes = order.map(|at| all[at].clone()).to_vec();
        images.push(stage.draw());
    }
    assert!(images.iter().all(|image| image.rgba == images[0].rgba));
    // Half of the light is from the front one, and half of the rest from the next.
    let middle = pixel(&images[0], 64, 64);
    assert!(middle[0] > middle[1] + 20, "{middle:?}");
    assert!((middle[1] - middle[2]).abs() < 4, "{middle:?}");
    assert!(middle[1] > 100 && middle[3] == 255, "{middle:?}");

    // With nothing behind, the window behind the scene shows.
    let mut alone = |opacity| {
        stage.scene.lock().unwrap().cubes = vec![see_through(Vec3::ZERO, RED, opacity)];
        stage.draw()
    };
    assert!((alpha(&alone(0.5), 64, 64)).abs_diff(128) < 3);
    assert_eq!(alpha(&alone(0.0), 64, 64), 0);
    assert_eq!(alpha(&alone(1.0), 64, 64), 255);
}

#[test]
fn what_is_see_through_has_a_lighter_shadow() {
    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.light = Light {
            toward: Vec3::new(-1.0, 0.0, 1.0),
            ..Light::default()
        };
        scene.cubes = vec![
            Cube {
                position: Vec3::new(0.0, 0.0, -1.0),
                scale: Vec3::new(4.0, 4.0, 1.0),
                ..Cube::default()
            },
            Cube {
                position: Vec3::new(-1.0, 0.0, 1.0),
                scale: Vec3::splat(0.4),
                ..Cube::default()
            },
        ];
    }
    let view = rndr_motion::View {
        camera: stage.scene.lock().unwrap().camera,
        size: [SIZE as f32; 2],
    };
    let [x, y] = view.project(Vec3::new(0.5, 0.0, -0.5)).unwrap();
    let mut shade = |opacity| {
        stage.scene.lock().unwrap().cubes[1].look.opacity = opacity;
        brightness(&stage.draw(), x as u32, y as u32)
    };
    let [full, half, none] = [1.0, 0.5, 0.0].map(&mut shade);
    assert!(full + 20 < half && half + 20 < none, "{full} {half} {none}");
}

#[test]
fn a_whole_character_can_be_seen_through() {
    let mut stage = Stage::new();
    let mut project = Project::default();
    let model = Arc::new(Model::read(person::glb()).unwrap());
    let id = project.add_model(model, "Someone", Vec3::ZERO).unwrap();
    let camera = OrbitCamera {
        target: project.document().placed(id, 0.0).unwrap().cube.position,
        yaw: 0.0,
        pitch: 0.0,
        ..OrbitCamera::default()
    };
    let mut draw = |opacity| {
        let look = Look {
            opacity,
            ..Look::default()
        };
        project.edit(Edit::SetLook(id, Some(look))).unwrap();
        let mut scene = project.document().scene(0.0, camera);
        scene.floor = Floor::None;
        *stage.scene.lock().unwrap() = scene;
        stage.draw()
    };
    let [solid, half, gone] = [1.0, 0.5, 0.0].map(&mut draw);
    let mut seen = 0;
    for at in 0..SIZE * SIZE {
        let [a, b, c] = [&solid, &half, &gone].map(|i| alpha(i, at % SIZE, at / SIZE));
        assert_eq!(c, 0);
        if a == 255 {
            seen += 1;
            // Never twice as much where one limb is before another.
            assert!(b.abs_diff(128) < 3 || b < 128, "{b}");
        }
    }
    assert!(seen > 100, "{seen}");
}

#[test]
fn sparks_shine_and_dust_is_lit_and_both_go_behind_things() {
    let mut stage = Stage::new();
    let spark = |glow, speck| Spark {
        at: Vec3::ZERO,
        size: 0.5,
        color: Color::rgb(1.0, 0.6, 0.2),
        glow,
        speck,
        turn: 0.0,
    };
    let mut draw = |spark: Spark, cubes: Vec<Cube>, ambient| {
        let mut scene = stage.scene.lock().unwrap();
        scene.light.ambient = ambient;
        (scene.sparks, scene.cubes) = (vec![spark], cubes);
        drop(scene);
        stage.draw()
    };
    for speck in [Speck::Soft, Speck::Star, Speck::Flake] {
        let lit = pixel(&draw(spark(1.0, speck), Vec::new(), 0.0), 64, 64);
        assert!(lit[0] > 180 && lit[0] > lit[2] + 60, "{speck:?} {lit:?}");
        let dust = pixel(&draw(spark(0.0, speck), Vec::new(), 0.0), 64, 64);
        assert!(dust[0] < 3 && dust[3] > 150, "{speck:?} {dust:?}");
        let dust = pixel(&draw(spark(0.0, speck), Vec::new(), 1.0), 64, 64);
        assert!(dust[0] > 150, "{speck:?} {dust:?}");
    }
    let soft = draw(spark(1.0, Speck::Soft), Vec::new(), 0.0);
    assert_eq!(alpha(&soft, 3, 3), 0, "it ends");
    let wall = Cube {
        position: Vec3::Z,
        color: BLUE,
        ..Cube::default()
    };
    let behind = draw(spark(1.0, Speck::Soft), vec![wall], 1.25);
    assert_eq!(channel(&behind, 64, 64), Some(2));
}

/// Changed forms and see-through ones are drawn too, and shade what is below.
#[test]
fn a_made_shape_shows_what_is_through_its_hole_and_in_its_shadow() {
    let mut stage = Stage::new();
    let [ring, ..] = made();
    let behind = Cube {
        position: Vec3::NEG_Z * 3.0,
        scale: Vec3::splat(3.0),
        color: BLUE,
        ..Cube::default()
    };
    let show = |shape: &Shape, opacity: f32| {
        let mut cube = Cube {
            shape: shape.clone(),
            scale: Vec3::new(2.0, 2.0, 0.3),
            color: RED,
            ..Cube::default()
        };
        cube.look.opacity = opacity;
        cube
    };
    let middle = SIZE / 2;
    stage.scene.lock().unwrap().cubes = vec![behind.clone(), show(&ring, 1.0)];
    let image = stage.draw();
    assert_eq!(channel(&image, middle, middle), Some(2), "through the hole");
    assert_eq!(channel(&image, middle + 28, middle), Some(0));
    stage.scene.lock().unwrap().cubes[1] = show(&ring, 0.5);
    let image = stage.draw();
    let [red, _, blue] = [0, 1, 2].map(|c| pixel(&image, middle + 28, middle)[c]);
    assert!(red > 100 && blue > 100, "{red} {blue}");

    // From above, light falls through a ring that stands over the floor.
    let mut scene = stage.scene.lock().unwrap();
    scene.cubes = vec![Cube {
        shape: ring,
        position: Vec3::Y * 1.5,
        rotation: Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
        scale: Vec3::new(2.0, 2.0, 0.1),
        ..Cube::default()
    }];
    scene.floor = Floor::Plain;
    scene.light = Light {
        toward: Vec3::Y,
        ..Light::default()
    };
    scene.camera.pitch = 0.3;
    scene.camera.target = Vec3::ZERO;
    let view = rndr_motion::View {
        camera: scene.camera,
        size: [SIZE as f32; 2],
    };
    drop(scene);
    let image = stage.draw();
    let at = |x: f32| {
        let [x, y] = view.project(Vec3::new(x, 0.0, 0.0)).unwrap();
        alpha(&image, x as u32, y as u32)
    };
    assert!(at(0.6) > at(0.0) + 50, "{} {}", at(0.6), at(0.0));
}

#[test]
fn pbr_metallic_roughness_and_clearcoat_reflect_the_sky() {
    let mut stage = Stage::new();
    let render_sphere = |stage: &mut Stage, look: Look| {
        {
            let mut scene = stage.scene.lock().unwrap();
            scene.sky = Some(Sky::new(SkyKind::Sunset));
            scene.light = SkyKind::Sunset.light();
            scene.floor = Floor::Plain;
            scene.camera = OrbitCamera {
                target: Vec3::Y * 0.6,
                yaw: 0.35,
                pitch: 0.18,
                distance: 2.6,
                ..OrbitCamera::default()
            };
            scene.cubes = vec![Cube {
                shape: Shape::Sphere,
                position: Vec3::Y * 0.6,
                color: Color::rgb(0.95, 0.78, 0.32),
                look,
                ..Cube::default()
            }];
        }
        stage.draw()
    };

    let matte = render_sphere(
        &mut stage,
        Look {
            metallic: 0.0,
            roughness: Some(0.92),
            ..Look::default()
        },
    );
    let gold = render_sphere(
        &mut stage,
        Look {
            metallic: 1.0,
            roughness: Some(0.08),
            ..Look::default()
        },
    );
    let clearcoated = render_sphere(
        &mut stage,
        Look {
            metallic: 0.0,
            roughness: Some(0.85),
            clearcoat: 1.0,
            ..Look::default()
        },
    );

    // Polished gold reflects the sky environment strongly and differs visibly from matte.
    let diff = |a: &RgbaImage, b: &RgbaImage| -> i64 {
        (44..84)
            .flat_map(|y| (44..84).map(move |x| apart(pixel(a, x, y), pixel(b, x, y)) as i64))
            .sum()
    };
    assert!(
        diff(&matte, &gold) > 30_000,
        "metallic IBL reflection should change appearance"
    );
    assert!(
        diff(&matte, &clearcoated) > 4_000,
        "clearcoat specular lobe should visibly add sheen"
    );
}

#[test]
fn all_viewport_inspection_modes_render_distinct_diagnostic_buffers() {
    use rndr_motion::ViewMode;

    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.sky = Some(Sky::new(SkyKind::Day));
        scene.light = SkyKind::Day.light();
        scene.floor = Floor::Plain;
        scene.camera = OrbitCamera {
            target: Vec3::Y * 0.5,
            yaw: 0.0,
            pitch: 0.35,
            distance: 3.2,
            ..OrbitCamera::default()
        };
        scene.cubes = vec![Cube {
            position: Vec3::Y * 0.5,
            color: Color::rgb(0.8, 0.25, 0.2),
            look: Look {
                metallic: 1.0,
                roughness: Some(0.25),
                ..Look::default()
            },
            ..Cube::default()
        }];
    }

    let mut draw_mode = |mode: ViewMode| {
        stage.scene.lock().unwrap().view_mode = mode;
        stage.draw()
    };

    let normals = draw_mode(ViewMode::Normals);
    let front_n = pixel(&normals, 64, 72);
    // Front face points toward +Z => linear (0.5, 0.5, 1.0) => sRGB ~(187, 187, 255).
    assert!(
        front_n[2] > 235 && front_n[0].abs_diff(187) < 20,
        "{front_n:?}"
    );

    let material = draw_mode(ViewMode::Material);
    let mat_px = pixel(&material, 64, 72);
    // Material view packs AO in R, roughness (0.25) in G, metallic (1.0) in B.
    assert!(mat_px[2] > 230 && mat_px[1] < 160, "{mat_px:?}");

    let clay = draw_mode(ViewMode::Clay);
    let clay_px = pixel(&clay, 64, 72);
    // Clay overrides red albedo with neutral gray-beige shading.
    assert!((clay_px[0] - clay_px[2]).abs() < 30, "{clay_px:?}");

    // Ensure every remaining ViewMode renders cleanly without GPU errors.
    for mode in [
        ViewMode::Lit,
        ViewMode::Unlit,
        ViewMode::AmbientOcclusion,
        ViewMode::Cascades,
        ViewMode::Wireframe,
    ] {
        let img = draw_mode(mode);
        assert_eq!(alpha(&img, 64, 72), 255, "{mode:?}");
    }
}

#[cfg(feature = "design")]
#[test]
fn cad_shelled_and_swept_design_renders_and_round_trips_through_glb() {
    use rndr_motion::{Bench, Design, Flat, Spot, What};

    let mut design = Design::new(What::Pull {
        spot: Spot::LYING,
        drawing: Flat::rectangle(1.2, 1.2),
        range: [0.0, 1.0],
        cuts: false,
    });
    design.add(What::Shell {
        thickness: 0.12,
        open: Vec::new(),
    });
    design.add(What::Sweep {
        drawing: Flat::round(0.22, 0.22),
        path: vec![
            Vec3::new(0.55, 0.25, 0.0),
            Vec3::new(0.95, 0.5, 0.0),
            Vec3::new(0.55, 0.75, 0.0),
        ],
        smooth: true,
        twist: 0.0,
        scale_end: 1.0,
        cuts: false,
    });

    let mut bench = Bench::default();
    let built = bench.build(&design, false).unwrap();
    let look = Look {
        metallic: 0.9,
        roughness: Some(0.2),
        clearcoat: 0.5,
        ..Look::default()
    };
    let glb = built
        .form
        .to_glb("CadMug", Color::rgb(0.85, 0.45, 0.18), look);
    let imported = Arc::new(Model::read(glb).unwrap());

    let mut stage = Stage::new();
    let mut project = Project::default();
    project
        .add_model(imported, "ImportedCad", Vec3::ZERO)
        .unwrap();
    let mut scene = project.document().scene(
        0.0,
        OrbitCamera {
            target: Vec3::Y * 0.5,
            yaw: 0.4,
            pitch: 0.3,
            distance: 3.0,
            ..OrbitCamera::default()
        },
    );
    scene.sky = Some(Sky::new(SkyKind::Day));
    scene.light = SkyKind::Day.light();
    *stage.scene.lock().unwrap() = scene;

    let image = stage.draw();
    let center = pixel(&image, 64, 64);
    assert_eq!(center[3], 255);
    assert!(
        center[0] > 20,
        "imported CAD GLB should render visibly: {center:?}"
    );
}

#[test]
fn skyless_white_canvas_stays_pure_white_with_no_bloom_halo_when_another_cube_glows() {
    // Regression for 250-8 (white canvas turning 247 grey) and 250-9 (white surface bloom halo).
    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.sky = None;
        scene.floor = Floor::None;
        scene.ao_strength = 0.0;
        scene.light.intensity = 0.8;
        scene.light.ambient = 0.25;
        scene.light.toward = Vec3::Z;
        scene.camera = OrbitCamera {
            target: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            distance: 3.5,
            ..OrbitCamera::default()
        };
        let mut white_cube = Cube {
            position: Vec3::ZERO,
            color: Color::WHITE,
            ..Cube::default()
        };
        white_cube.canvases.insert(Face::Front, solid(Color::WHITE));
        // Off-screen glowing cube activates the HDR/bloom composite path.
        let glow_cube = Cube {
            position: Vec3::new(10.0, 0.0, 0.0),
            color: Color::WHITE,
            look: Look {
                glow: 0.4,
                ..Look::default()
            },
            ..Cube::default()
        };
        scene.cubes = vec![white_cube, glow_cube];
    }
    let img = stage.draw();
    let center = pixel(&img, 64, 64);
    assert_eq!(
        center,
        [255, 255, 255, 255],
        "white canvas without sky must remain pure white 255 (250-8)"
    );
    // Pixels outside the white cube in the transparent background must stay 0 (no bloom halo, 250-9).
    let outside = pixel(&img, 12, 12);
    assert_eq!(
        outside,
        [0, 0, 0, 0],
        "ordinary white surface must not emit a bloom halo into background (250-9)"
    );
}

#[cfg(feature = "design")]
#[test]
fn translucent_glb_round_trip_and_skinned_wireframe_are_visible() {
    use rndr_motion::{Bench, Design, Flat, Spot, ViewMode, What};

    // 250-11: Form exported with opacity 0.4 must still be visible when re-imported.
    let design = Design::new(What::Pull {
        spot: Spot::LYING,
        drawing: Flat::rectangle(1.2, 1.2),
        range: [0.0, 1.2],
        cuts: false,
    });
    let built = Bench::default().build(&design, false).unwrap();
    let glb_clear = built.form.to_glb(
        "GlassBlock",
        Color::rgb(0.2, 0.6, 0.9),
        Look {
            opacity: 0.4,
            ..Look::default()
        },
    );
    let model_clear = Arc::new(Model::read(glb_clear).unwrap());
    let mut project = Project::default();
    project.add_model(model_clear, "Glass", Vec3::ZERO).unwrap();

    let mut stage = Stage::new();
    {
        let mut scene = project.document().scene(
            0.0,
            OrbitCamera {
                target: Vec3::Y * 0.6,
                yaw: 0.0,
                pitch: 0.0,
                distance: 3.0,
                ..OrbitCamera::default()
            },
        );
        scene.floor = Floor::None;
        scene.sky = None;
        *stage.scene.lock().unwrap() = scene;
    }
    let img_clear = stage.draw();
    let mid = pixel(&img_clear, 64, 64);
    assert!(
        mid[3] > 60 && mid[3] < 200,
        "translucent GLB with opacity 0.4 should render semi-transparent, got {mid:?}"
    );

    // 250-15: Wireframe mode must draw cyan triangle edges on imported skinned models.
    let glb_solid = built.form.to_glb(
        "SolidBlock",
        Color::rgb(0.6, 0.15, 0.15),
        Look {
            metallic: 0.0,
            roughness: Some(0.8),
            ..Look::default()
        },
    );
    let model_solid = Arc::new(Model::read(glb_solid).unwrap());
    let mut project2 = Project::default();
    project2
        .add_model(model_solid, "Solid", Vec3::ZERO)
        .unwrap();
    {
        let mut scene = project2.document().scene(
            0.0,
            OrbitCamera {
                target: Vec3::Y * 0.6,
                yaw: 0.35,
                pitch: 0.25,
                distance: 2.8,
                ..OrbitCamera::default()
            },
        );
        scene.floor = Floor::None;
        scene.sky = None;
        scene.view_mode = ViewMode::Lit;
        *stage.scene.lock().unwrap() = scene;
    }
    let lit = stage.draw();
    stage.scene.lock().unwrap().view_mode = ViewMode::Wireframe;
    let wire = stage.draw();
    let mut cyan_diff = 0usize;
    for y in 20..108 {
        for x in 20..108 {
            let a = pixel(&lit, x, y);
            let b = pixel(&wire, x, y);
            if b[3] > 200 && b[2] > a[2] + 40 && b[1] > a[1] + 40 {
                cyan_diff += 1;
            }
        }
    }
    assert!(
        cyan_diff > 20,
        "Wireframe mode must overlay cyan edges on skinned models (found {cyan_diff} edge pixels)"
    );
}

#[test]
fn local_point_spot_and_area_lights_illuminate_surfaces_in_the_dark() {
    use rndr_motion::LocalLight;

    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.light = Light {
            intensity: 0.0,
            ambient: 0.0,
            ..Light::default()
        };
        scene.camera = OrbitCamera {
            target: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            distance: 3.5,
            ..OrbitCamera::default()
        };
        scene.cubes = vec![Cube {
            position: Vec3::ZERO,
            scale: Vec3::new(3.0, 2.0, 0.2),
            color: Color::WHITE,
            look: Look {
                roughness: Some(0.45),
                ..Look::default()
            },
            ..Cube::default()
        }];
    }
    let dark = stage.draw();
    assert!(pixel(&dark, 64, 64)[0] < 3, "{:?}", pixel(&dark, 64, 64));

    // Red point light on the left, green spot aimed at the center, blue area light on the right.
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.lights = vec![
            LocalLight::point(Vec3::new(-1.0, 0.0, 1.0), RED, 4.0, 4.0),
            LocalLight::spot(
                Vec3::new(0.0, 0.0, 1.4),
                Vec3::NEG_Z,
                GREEN,
                6.0,
                5.0,
                0.15,
                0.30,
            ),
            LocalLight::area(
                Vec3::new(1.0, 0.0, 1.0),
                Vec3::NEG_X,
                Vec3::Y,
                0.8,
                0.8,
                BLUE,
                4.5,
                5.0,
            ),
        ];
    }
    let lit = stage.draw();
    let left_px = pixel(&lit, 36, 64);
    let mid_px = pixel(&lit, 64, 64);
    let right_px = pixel(&lit, 92, 64);
    assert!(
        left_px[0] > 70 && left_px[0] > left_px[2] + 25,
        "red point light should dominate left side: {left_px:?}"
    );
    assert!(
        mid_px[1] > 70 && mid_px[1] > mid_px[0] + 15,
        "green spot light should dominate center: {mid_px:?}"
    );
    assert!(
        right_px[2] > 60 && right_px[2] > right_px[0] + 20,
        "blue area light should dominate right side: {right_px:?}"
    );
}

#[test]
fn exponential_height_fog_and_volumetric_shafts_haze_distant_geometry() {
    use rndr_motion::Fog;

    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.sky = Some(Sky::new(SkyKind::Sunset));
        scene.light = SkyKind::Sunset.light();
        scene.camera = OrbitCamera {
            target: Vec3::new(0.0, 1.2, -6.0),
            yaw: 0.0,
            pitch: 0.08,
            distance: 9.0,
            ..OrbitCamera::default()
        };
        // Dark distant monolith so warm height fog haze is unmistakable.
        scene.cubes = vec![Cube {
            position: Vec3::new(0.0, 1.5, -14.0),
            scale: Vec3::new(5.0, 4.0, 1.0),
            color: Color::rgb(0.03, 0.04, 0.06),
            ..Cube::default()
        }];
    }
    let clear = stage.draw();
    let clear_mid = pixel(&clear, 64, 64);

    stage.scene.lock().unwrap().fog = Some(Fog {
        density: 0.08,
        height_falloff: 0.12,
        base_height: 0.0,
        inscattering: 0.65,
        color: Some(Color::rgb(0.92, 0.68, 0.45)),
        shafts: 0.45,
    });
    let foggy = stage.draw();
    let foggy_mid = pixel(&foggy, 64, 64);
    assert!(
        foggy_mid[0] > clear_mid[0] + 25,
        "warm height fog should lift distant dark surface: clear={clear_mid:?} foggy={foggy_mid:?}"
    );
}

#[test]
fn screen_space_reflections_mirror_colored_geometry_on_glossy_floor() {
    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.light = Light {
            toward: Vec3::new(0.0, 0.7, 0.7),
            intensity: 0.9,
            ambient: 0.35,
            ..Light::default()
        };
        scene.camera = OrbitCamera {
            target: Vec3::new(0.0, 0.4, 0.0),
            yaw: 0.0,
            pitch: 0.28,
            distance: 3.4,
            ..OrbitCamera::default()
        };
        scene.cubes = vec![
            // Glossy dark mirror floor slab.
            Cube {
                position: Vec3::new(0.0, -0.05, 0.0),
                scale: Vec3::new(6.0, 0.1, 6.0),
                color: Color::rgb(0.06, 0.07, 0.09),
                look: Look {
                    metallic: 0.1,
                    roughness: Some(0.05),
                    shine: 0.95,
                    ..Look::default()
                },
                ..Cube::default()
            },
            // Bright red monolith standing on the glossy floor.
            Cube {
                position: Vec3::new(0.0, 0.75, -0.6),
                scale: Vec3::new(1.4, 1.5, 0.5),
                color: RED,
                look: Look {
                    glow: 0.35,
                    roughness: Some(0.6),
                    ..Look::default()
                },
                ..Cube::default()
            },
        ];
        scene.ssr_strength = 0.0;
    }
    let off = stage.draw();

    stage.scene.lock().unwrap().ssr_strength = 0.95;
    let on = stage.draw();

    // Sample the mirror floor directly in front of the red monolith (lower third of image).
    let mut best_delta = 0i32;
    for y in 80..118 {
        for x in 48..80 {
            let p_off = pixel(&off, x, y);
            let p_on = pixel(&on, x, y);
            let delta = (p_on[0] - p_off[0]) - (p_on[2] - p_off[2]);
            if delta > best_delta {
                best_delta = delta;
            }
        }
    }
    assert!(
        best_delta > 25,
        "SSR should reflect red monolith onto glossy dark floor: best_red_delta={best_delta}"
    );
}

#[test]
fn procedural_terrain_and_instanced_foliage_render_with_altitude_splatting() {
    use rndr_motion::{Foliage, Terrain};

    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.sky = Some(Sky::new(SkyKind::Day));
        scene.light = SkyKind::Day.light();
        scene.floor = Floor::None;
        scene.camera = OrbitCamera {
            target: Vec3::new(0.0, 1.0, 0.0),
            yaw: 0.5,
            pitch: 0.45,
            distance: 14.0,
            ..OrbitCamera::default()
        };
        scene.terrain = Some(Terrain {
            size: 28.0,
            resolution: 32,
            height_scale: 4.5,
            snow_height: 2.6,
            foliage: Some(Foliage {
                density: 1.5,
                blade_height: 0.45,
                ..Foliage::default()
            }),
            ..Terrain::default()
        });
    }
    let img = stage.draw();
    // Lower/center pixels must contain visible green-tinted terrain/foliage geometry.
    let mut green_pixels = 0usize;
    for y in 52..116 {
        for x in 16..112 {
            let p = pixel(&img, x, y);
            if p[3] == 255 && p[1] > p[0] && p[1] > p[2] {
                green_pixels += 1;
            }
        }
    }
    assert!(
        green_pixels > 400,
        "procedural terrain + foliage should fill viewport with green lowlands: {green_pixels}"
    );
}

#[test]
fn painted_3d_pbr_surface_renders_albedo_metallic_roughness_and_normal_relief() {
    use rndr_motion::{PaintBrush, PaintCanvas3d, PaintChannel};

    let mut canvas = PaintCanvas3d::new(64, 64, Color::rgb(0.15, 0.2, 0.75), 0.0, 0.85);
    let brush = PaintBrush {
        size: 0.25,
        hardness: 0.7,
        opacity: 1.0,
        color: RED,
        metallic: 0.95,
        roughness: 0.12,
        height: 0.9,
        channels: PaintChannel {
            albedo: true,
            metallic: true,
            roughness: true,
            height: true,
        },
    };
    canvas.dab([0.5, 0.5], &brush);
    let canvas = Arc::new(canvas);

    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.sky = Some(Sky::new(SkyKind::Day));
        scene.light = SkyKind::Day.light();
        scene.camera = OrbitCamera {
            target: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            distance: 2.4,
            ..OrbitCamera::default()
        };
        let mut cube = Cube::default();
        cube.surface_paint.insert(Face::Front, Arc::clone(&canvas));
        scene.cubes = vec![cube];
    }

    // Lit view: center shows red painted dab while corner keeps blue base.
    let lit = stage.draw();
    let center = pixel(&lit, 64, 64);
    let corner = pixel(&lit, 38, 38);
    assert!(
        center[0] > center[2] + 35,
        "painted center should be red: {center:?}"
    );
    assert!(
        corner[2] > corner[0] + 35,
        "unpainted corner should stay blue: {corner:?}"
    );

    // Material inspection view verifies metallic (B) and roughness (G) channels updated on GPU.
    stage.scene.lock().unwrap().view_mode = rndr_motion::ViewMode::Material;
    let mat = stage.draw();
    let mat_center = pixel(&mat, 64, 64);
    let mat_corner = pixel(&mat, 38, 38);
    assert!(
        mat_center[2] > 200 && mat_corner[2] < 40,
        "metallic channel should reflect painted metal vs matte base: center={mat_center:?} corner={mat_corner:?}"
    );
    assert!(
        mat_center[1] + 60 < mat_corner[1],
        "roughness channel should reflect smooth painted center vs rough base: center={mat_center:?} corner={mat_corner:?}"
    );
}

#[test]
fn painted_bump_relief_lights_facing_slope_not_opposite_side() {
    // Regression test for 251-2: WGSL dpdy sign previously inverted tangent/bitangent,
    // causing raised strokes to shade like dents.
    use rndr_motion::{PaintBrush, PaintCanvas3d, PaintChannel};

    let mut canvas = PaintCanvas3d::new(64, 64, Color::rgb(0.65, 0.65, 0.65), 0.0, 0.85);
    canvas.set_normal_strength(6.0);
    let brush = PaintBrush {
        size: 0.24,
        hardness: 0.0,
        opacity: 1.0,
        height: 1.0,
        channels: PaintChannel {
            albedo: false,
            metallic: false,
            roughness: false,
            height: true,
        },
        ..PaintBrush::default()
    };
    canvas.dab([0.5, 0.5], &brush);

    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.floor = Floor::None;
        scene.ao_strength = 0.0;
        // Directional light strongly from the RIGHT (+X) and slightly forward (+Z).
        scene.light = Light {
            toward: Vec3::new(0.96, 0.0, 0.28).normalize(),
            intensity: 1.0,
            ambient: 0.05,
            ..Light::default()
        };
        scene.camera = OrbitCamera {
            target: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            distance: 2.2,
            ..OrbitCamera::default()
        };
        let mut cube = Cube {
            color: Color::rgb(0.65, 0.65, 0.65),
            ..Cube::default()
        };
        cube.surface_paint.insert(Face::Front, Arc::new(canvas));
        scene.cubes = vec![cube];
    }

    let pixels = stage.draw();
    // On a raised dome at (64, 64) lit from the right, the RIGHT slope (x ~ 72)
    // faces the light and must be brighter than the LEFT slope (x ~ 56).
    let left_slope = pixel(&pixels, 56, 64);
    let right_slope = pixel(&pixels, 72, 64);
    assert!(
        right_slope[0] > left_slope[0] + 20,
        "raised bump lit from +X must be brighter on right slope than left slope: left={left_slope:?} right={right_slope:?}"
    );
}

#[test]
fn local_light_keeps_specular_highlight_on_transparent_glass() {
    // Regression test for 251-7: local light specular must go through `total_spec`
    // so low-opacity glass retains highlights like the directional sun.
    use rndr_motion::LocalLight;

    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.floor = Floor::None;
        scene.ao_strength = 0.0;
        scene.light.intensity = 0.0;
        scene.light.ambient = 0.0;
        scene.camera = OrbitCamera {
            target: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            distance: 2.6,
            ..OrbitCamera::default()
        };
        scene.cubes = vec![Cube {
            shape: Shape::Sphere,
            color: Color::rgb(0.2, 0.2, 0.2),
            look: Look {
                opacity: 0.1,
                roughness: Some(0.08),
                ..Look::default()
            },
            ..Cube::default()
        }];
        scene.lights = vec![LocalLight::point(
            Vec3::new(0.0, 0.0, 2.5),
            Color::WHITE,
            25.0,
            15.0,
        )];
    }

    let pixels = stage.draw();
    let center = pixel(&pixels, 64, 64);
    assert!(
        center[0] > 90 && center[1] > 90 && center[2] > 90,
        "low-opacity glass sphere lit by point light must keep bright specular highlight: {center:?}"
    );
}

#[test]
fn replacing_paint_canvas_arc_with_same_revision_updates_rendered_face() {
    // Regression test for 251-8: cache tracks Arc<PaintCanvas3d> via Arc::ptr_eq so
    // replacing a canvas with a fresh rev-1 canvas always re-uploads.
    use rndr_motion::PaintCanvas3d;

    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.floor = Floor::None;
        scene.camera = OrbitCamera {
            target: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            distance: 2.2,
            ..OrbitCamera::default()
        };
        let red = Arc::new(PaintCanvas3d::new(32, 32, RED, 0.0, 0.8));
        let mut cube = Cube::default();
        cube.surface_paint.insert(Face::Front, red);
        scene.cubes = vec![cube];
    }
    let first = stage.draw();
    let c1 = pixel(&first, 64, 64);
    assert!(c1[0] > c1[2] + 60, "first canvas should be red: {c1:?}");

    // Drop red canvas and insert a brand new blue canvas of identical size and revision 1.
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.cubes[0].surface_paint.clear();
        let blue = Arc::new(PaintCanvas3d::new(32, 32, BLUE, 0.0, 0.8));
        scene.cubes[0].surface_paint.insert(Face::Front, blue);
    }
    let second = stage.draw();
    let c2 = pixel(&second, 64, 64);
    assert!(
        c2[2] > c2[0] + 60,
        "replaced rev-1 canvas must update to blue: {c2:?}"
    );
}

#[test]
fn transparent_paint_canvas_premultiplies_alpha_without_overbright_halo() {
    // Regression test for 251-12: transparent white canvas over a grey cube must not
    // add full white over the face.
    use rndr_motion::PaintCanvas3d;

    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.floor = Floor::None;
        scene.ao_strength = 0.0;
        scene.light = Light {
            toward: Vec3::new(0.0, 0.0, 1.0),
            intensity: 0.8,
            ambient: 0.2,
            ..Light::default()
        };
        scene.camera = OrbitCamera {
            target: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            distance: 2.2,
            ..OrbitCamera::default()
        };
        scene.cubes = vec![Cube {
            color: Color::rgb(0.4, 0.4, 0.4),
            ..Cube::default()
        }];
    }
    let bare = stage.draw();
    let bare_px = pixel(&bare, 64, 64);

    // Attach a transparent-white PaintCanvas3d (alpha = 0). It must render identically to bare.
    {
        let mut scene = stage.scene.lock().unwrap();
        let clear_white = Arc::new(PaintCanvas3d::new(
            32,
            32,
            Color::rgba(1.0, 1.0, 1.0, 0.0),
            0.0,
            0.85,
        ));
        scene.cubes[0]
            .surface_paint
            .insert(Face::Front, clear_white);
    }
    let with_clear = stage.draw();
    let clear_px = pixel(&with_clear, 64, 64);
    assert!(
        (clear_px[0] - bare_px[0]).abs() <= 4,
        "alpha=0 white paint canvas must not brighten cube: bare={bare_px:?} with_clear={clear_px:?}"
    );
}

#[test]
fn skyless_white_fog_is_not_double_premultiplied() {
    // Regression test for 251-11: with sky=None and white fog, background pixel RGB must
    // match its premultiplied alpha (rgb ≈ a), not rgb ≈ a^2.
    use rndr_motion::Fog;

    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.sky = None;
        scene.floor = Floor::None;
        scene.fog = Some(Fog {
            density: 0.02,
            height_falloff: 0.0,
            base_height: 0.0,
            inscattering: 0.0,
            color: Some(Color::WHITE),
            shafts: 0.0,
        });
    }
    let pixels = stage.draw();
    let bg = pixel(&pixels, 64, 64);
    // In sRGB output, linear premultiplied white (alpha, alpha, alpha) encodes to
    // srgb(alpha) > alpha, whereas double-premultiplied (alpha^2) is much dimmer.
    assert!(
        bg[3] > 100 && bg[3] < 230,
        "expected mid-transmittance sky-less fog alpha, got {bg:?}"
    );
    assert!(
        bg[0] >= bg[3],
        "white sky-less fog RGB must not be darkened by double-premultiplying alpha: {bg:?}"
    );
}

#[test]
fn clear_surface_and_spark_in_fog_use_their_own_distance() {
    // Regression test for 251-13: a near transparent sphere or bright spark in dense fog
    // with open sky behind must not be fogged as if 60 units away.
    use rndr_motion::Fog;

    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.sky = Some(Sky::new(SkyKind::Day));
        scene.floor = Floor::None;
        scene.light = Light {
            toward: Vec3::new(0.0, 0.5, 1.0).normalize(),
            intensity: 1.0,
            ambient: 0.3,
            ..Light::default()
        };
        scene.camera = OrbitCamera {
            target: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            distance: 2.2,
            ..OrbitCamera::default()
        };
        scene.fog = Some(Fog {
            density: 0.14,
            height_falloff: 0.0,
            base_height: 0.0,
            inscattering: 0.0,
            color: Some(Color::rgb(0.05, 0.05, 0.05)),
            shafts: 0.0,
        });
        scene.cubes = vec![Cube {
            shape: Shape::Sphere,
            color: RED,
            look: Look {
                opacity: 0.65,
                ..Look::default()
            },
            ..Cube::default()
        }];
        scene.sparks = vec![Spark {
            at: Vec3::new(0.7, 0.0, 0.0),
            size: 0.35,
            color: Color::rgb(0.2, 1.0, 0.2),
            glow: 2.5,
            speck: Speck::Soft,
            turn: 0.0,
        }];
    }
    let pixels = stage.draw();
    let sphere_px = pixel(&pixels, 64, 64);
    let sky_px = pixel(&pixels, 8, 8);
    assert!(
        sphere_px[0] > sky_px[0] + 60,
        "near clear red sphere must stay vivid in front of dark fogged sky: sphere={sphere_px:?} sky={sky_px:?}"
    );
    // Find brightest green pixel from the near spark on the right half.
    let mut best_green = 0i32;
    for y in 40..88 {
        for x in 76..120 {
            best_green = best_green.max(pixel(&pixels, x, y)[1]);
        }
    }
    assert!(
        best_green > sky_px[1] + 80,
        "near glowing spark must shine in front of dark fogged sky: best_green={best_green} sky={sky_px:?}"
    );
}

#[test]
fn dense_fog_suppresses_bloom_of_distant_glowing_cube() {
    // Regression test for 251-15: bloom runs after SSR + fog composite so a distant
    // glowing cube hidden behind opaque black fog does not cast a bloom halo in front.
    use rndr_motion::Fog;

    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.sky = None;
        scene.floor = Floor::None;
        scene.light.intensity = 0.0;
        scene.light.ambient = 0.0;
        scene.camera = OrbitCamera {
            target: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            distance: 4.0,
            ..OrbitCamera::default()
        };
        scene.cubes = vec![Cube {
            position: Vec3::new(0.0, 0.0, -25.0),
            scale: Vec3::splat(6.0),
            color: Color::WHITE,
            look: Look {
                glow: 4.0,
                ..Look::default()
            },
            ..Cube::default()
        }];
    }
    let clear = stage.draw();
    let clear_center = pixel(&clear, 64, 64);
    assert!(
        clear_center[0] > 200,
        "unfogged glowing cube should be bright: {clear_center:?}"
    );

    stage.scene.lock().unwrap().fog = Some(Fog {
        density: 0.35,
        height_falloff: 0.0,
        base_height: 0.0,
        inscattering: 0.0,
        color: Some(Color::BLACK),
        shafts: 0.0,
    });
    let fogged = stage.draw();
    let fogged_center = pixel(&fogged, 64, 64);
    let fogged_halo = pixel(&fogged, 80, 64);
    assert!(
        fogged_center[0] < 30 && fogged_halo[0] < 20,
        "dense black fog must suppress both distant glow and its bloom halo: center={fogged_center:?} halo={fogged_halo:?}"
    );
}

#[test]
fn ssr_tints_gold_metallic_reflections_and_preserves_dielectric_albedo() {
    // Regression test for 251-17: SSR must weight reflections by material F0/metallic
    // instead of applying a 0.35 floor over raw hit colour.
    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.sky = Some(Sky::new(SkyKind::Day));
        scene.light = SkyKind::Day.light();
        scene.floor = Floor::None;
        scene.ssr_strength = 1.0;
        scene.camera = OrbitCamera {
            target: Vec3::new(0.0, 0.4, 0.0),
            yaw: 0.0,
            pitch: 0.35,
            distance: 4.2,
            ..OrbitCamera::default()
        };
        // Gold mirror floor reflecting a bright white back wall.
        scene.cubes = vec![
            Cube {
                position: Vec3::new(0.0, -0.05, 0.0),
                scale: Vec3::new(8.0, 0.1, 8.0),
                color: Color::rgb(1.0, 0.72, 0.15),
                look: Look {
                    metallic: 1.0,
                    roughness: Some(0.05),
                    ..Look::default()
                },
                ..Cube::default()
            },
            Cube {
                position: Vec3::new(0.0, 1.4, -2.0),
                scale: Vec3::new(6.0, 2.8, 0.2),
                color: Color::WHITE,
                look: Look {
                    glow: 1.5,
                    ..Look::default()
                },
                ..Cube::default()
            },
        ];
    }
    let gold_img = stage.draw();
    let gold_refl = pixel(&gold_img, 64, 96);
    assert!(
        gold_refl[0] > gold_refl[2] + 50,
        "polished gold floor reflecting white wall must stay gold-tinted, not white: {gold_refl:?}"
    );

    // Now test a smooth red dielectric slab seen steeply from above: it must stay red
    // (only ~4% Fresnel reflection, not 35% washed out).
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.camera = OrbitCamera {
            target: Vec3::new(0.0, 0.0, 0.0),
            yaw: 0.0,
            pitch: 1.15,
            distance: 4.0,
            ..OrbitCamera::default()
        };
        scene.cubes[0].color = RED;
        scene.cubes[0].look.metallic = 0.0;
        scene.cubes[0].look.roughness = Some(0.05);
    }
    let red_img = stage.draw();
    let red_px = pixel(&red_img, 64, 64);
    assert!(
        red_px[0] > red_px[1] + 80 && red_px[0] > red_px[2] + 80,
        "smooth red dielectric seen steeply from above must preserve red albedo: {red_px:?}"
    );
}

#[test]
fn ssr_respects_painted_metallic_roughness_override() {
    // Regression test for 251-10: G-buffer prepass must read painted roughness/metallic so
    // a glossy metallic patch painted on a rough cube reflects via SSR.
    use rndr_motion::PaintCanvas3d;

    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.sky = None;
        scene.floor = Floor::None;
        scene.light = Light {
            toward: Vec3::new(0.0, 1.0, 0.4).normalize(),
            intensity: 0.8,
            ambient: 0.2,
            ..Light::default()
        };
        scene.ssr_strength = 1.0;
        scene.camera = OrbitCamera {
            target: Vec3::new(0.0, 0.4, 0.0),
            yaw: 0.0,
            pitch: 0.35,
            distance: 4.0,
            ..OrbitCamera::default()
        };
        let mut floor = Cube {
            position: Vec3::new(0.0, -0.05, 0.0),
            scale: Vec3::new(8.0, 0.1, 8.0),
            color: Color::rgb(0.2, 0.2, 0.2),
            // Base roughness 0.90 is well above SSR's 0.55 limit.
            look: Look {
                metallic: 0.0,
                roughness: Some(0.90),
                ..Look::default()
            },
            ..Cube::default()
        };
        let mirror_paint = Arc::new(PaintCanvas3d::new(16, 16, Color::WHITE, 1.0, 0.05));
        floor.surface_paint.insert(Face::Top, mirror_paint);
        let wall = Cube {
            position: Vec3::new(0.0, 1.3, -2.0),
            scale: Vec3::new(6.0, 2.6, 0.2),
            color: Color::rgb(1.0, 0.05, 0.05),
            look: Look {
                glow: 0.6,
                ..Look::default()
            },
            ..Cube::default()
        };
        scene.cubes = vec![floor, wall];
        scene.ssr_strength = 0.0;
    }
    let no_ssr = stage.draw();
    let base_px = pixel(&no_ssr, 64, 96);
    stage.scene.lock().unwrap().ssr_strength = 1.0;
    let with_paint = stage.draw();
    let refl = pixel(&with_paint, 64, 96);
    assert!(
        refl[0] > refl[2] + 50 && (refl[0] - refl[2]) > (base_px[0] - base_px[2]) + 40,
        "rough floor painted with roughness=0.05 metallic=1.0 must reflect red wall via SSR: base={base_px:?} refl={refl:?}"
    );
}

#[test]
fn ssr_does_not_paint_background_reflections_over_skinned_model() {
    // Regression test for 251-4: skinned models write their own normal/roughness to the
    // G-buffer so a matte character in front of a glossy floor does not receive floor SSR.
    let model = Arc::new(Model::read(person::glb()).unwrap());
    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.sky = None;
        scene.floor = Floor::None;
        scene.light = Light {
            toward: Vec3::new(0.0, 0.5, 1.0).normalize(),
            intensity: 0.8,
            ambient: 0.2,
            ..Light::default()
        };
        scene.camera = OrbitCamera {
            target: Vec3::new(0.0, 0.5, 0.0),
            yaw: 0.0,
            pitch: 0.25,
            distance: 3.4,
            ..OrbitCamera::default()
        };
        let bone = Cube {
            shape: Shape::Bone,
            position: Vec3::ZERO,
            scale: Vec3::ONE,
            look: Look {
                roughness: Some(0.95),
                ..Look::default()
            },
            ..Cube::default()
        };
        // Glossy mirror backdrop directly behind the character and bright red wall facing it.
        let backdrop = Cube {
            position: Vec3::new(0.0, 0.5, -1.5),
            scale: Vec3::new(6.0, 4.0, 0.2),
            color: Color::WHITE,
            look: Look {
                metallic: 1.0,
                roughness: Some(0.05),
                ..Look::default()
            },
            ..Cube::default()
        };
        let red_light_panel = Cube {
            position: Vec3::new(0.0, 0.5, 3.0),
            scale: Vec3::new(6.0, 4.0, 0.2),
            color: RED,
            look: Look {
                glow: 3.0,
                ..Look::default()
            },
            ..Cube::default()
        };
        scene.cubes = vec![bone, backdrop, red_light_panel];
        scene.skins = vec![rndr_motion::Skin {
            model,
            bones: vec![0],
            morphs: Vec::new(),
        }];
        scene.ssr_strength = 0.0;
    }
    let no_ssr = stage.draw();
    let px_no_ssr = pixel(&no_ssr, 64, 64);

    stage.scene.lock().unwrap().ssr_strength = 1.0;
    let with_ssr = stage.draw();
    let px_with_ssr = pixel(&with_ssr, 64, 64);

    assert!(
        (px_with_ssr[0] - px_no_ssr[0]).abs() <= 10
            && (px_with_ssr[1] - px_no_ssr[1]).abs() <= 10
            && (px_with_ssr[2] - px_no_ssr[2]).abs() <= 10,
        "matte skinned model must not inherit background mirror SSR: no_ssr={px_no_ssr:?} with_ssr={px_with_ssr:?}"
    );
}

#[test]
fn foliage_keeps_near_fog_depth_when_ssr_is_enabled() {
    // Regression test for 251-9: enabling SSR must keep foliage in the 1x depth/G-buffer
    // so grass blades are not fogged as distant sky.
    use rndr_motion::{Fog, Foliage, Terrain};

    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.sky = Some(Sky::new(SkyKind::Day));
        scene.light = SkyKind::Day.light();
        scene.floor = Floor::None;
        scene.camera = OrbitCamera {
            target: Vec3::new(0.0, 0.4, 0.0),
            yaw: 0.0,
            pitch: 0.08,
            distance: 2.5,
            ..OrbitCamera::default()
        };
        scene.fog = Some(Fog {
            density: 0.10,
            height_falloff: 0.0,
            base_height: 0.0,
            inscattering: 0.0,
            color: Some(Color::rgb(0.9, 0.1, 0.9)),
            shafts: 0.0,
        });
        let mut terrain = Terrain {
            size: 16.0,
            resolution: 16,
            height_scale: 0.0,
            heights: Some(vec![0.0; 16 * 16]),
            foliage: Some(Foliage {
                density: 8.0,
                blade_height: 1.0,
                wind_strength: 0.0,
                ..Foliage::default()
            }),
            ..Terrain::default()
        };
        terrain.ensure_heights();
        scene.terrain = Some(terrain);
        scene.ssr_strength = 0.0;
    }
    let off = stage.draw();
    stage.scene.lock().unwrap().ssr_strength = 0.8;
    let on = stage.draw();

    // Count green grass pixels in the upper half (seen against sky) with SSR off vs on.
    let count_green = |img: &RgbaImage| -> usize {
        let mut n = 0;
        for y in 24..72 {
            for x in 16..112 {
                let p = pixel(img, x, y);
                if p[1] > p[0] + 10 && p[1] > p[2] + 10 {
                    n += 1;
                }
            }
        }
        n
    };
    let green_off = count_green(&off);
    let green_on = count_green(&on);
    assert!(
        green_off > 40 && green_on * 2 >= green_off,
        "enabling SSR must not drop foliage from fog depth buffer: off={green_off} on={green_on}"
    );
}

#[test]
fn distant_geometry_fog_matches_sky_without_horizon_band() {
    // Regression test for 251-18: solid geometry beyond 60 units (e.g. 90 units away)
    // must use the same max fog distance cap as the sky behind it so it is never foggier
    // than the sky.
    use rndr_motion::Fog;

    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.sky = None;
        scene.floor = Floor::None;
        scene.light.intensity = 0.0;
        scene.light.ambient = 0.0;
        scene.camera = OrbitCamera {
            target: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            distance: 4.0,
            ..OrbitCamera::default()
        };
        scene.fog = Some(Fog {
            density: 0.03,
            height_falloff: 0.0,
            base_height: 0.0,
            inscattering: 0.0,
            color: Some(Color::rgb(0.4, 0.7, 0.9)),
            shafts: 0.0,
        });
        // Black wall 90 units away covering the bottom half of the viewport;
        // top half is cleared sky (depth = 1.0).
        scene.cubes = vec![Cube {
            position: Vec3::new(0.0, -40.0, -86.0),
            scale: Vec3::new(200.0, 80.0, 2.0),
            color: Color::BLACK,
            ..Cube::default()
        }];
    }
    let pixels = stage.draw();
    let sky_px = pixel(&pixels, 64, 16);
    let far_wall_px = pixel(&pixels, 64, 108);
    // Both rays see black behind fog and both clamp at SKY_MAX_DIST (60 units), so
    // their in-scattered fog RGB must closely match (no darker/brighter band at 60 or 143 units).
    assert!(
        (sky_px[2] - far_wall_px[2]).abs() <= 6,
        "solid geometry beyond max fog dist must match sky fog intensity: sky={sky_px:?} wall={far_wall_px:?}"
    );
}

#[test]
fn cinematic_postfx_applies_vignette_desaturation_and_dof() {
    use rndr_motion::PostProcess;

    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.sky = Some(Sky::new(SkyKind::Day));
        scene.light = SkyKind::Day.light();
        scene.camera = OrbitCamera {
            target: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            distance: 3.0,
            ..OrbitCamera::default()
        };
        scene.cubes = vec![Cube {
            position: Vec3::ZERO,
            scale: Vec3::new(5.0, 5.0, 0.2),
            color: RED,
            ..Cube::default()
        }];
    }
    let neutral = stage.draw();
    let neutral_center = pixel(&neutral, 64, 64);
    assert!(
        neutral_center[0] > neutral_center[2] + 50,
        "neutral red wall should be strongly red: {neutral_center:?}"
    );

    // Enable monochrome color grading + vignette + shallow DoF.
    stage.scene.lock().unwrap().post = PostProcess {
        dof_focus_distance: 3.0,
        dof_aperture: 0.5,
        vignette: 0.85,
        saturation: 0.0,
        ..PostProcess::neutral()
    };
    let graded = stage.draw();
    let graded_center = pixel(&graded, 64, 64);
    let graded_corner = pixel(&graded, 6, 6);
    assert!(
        (graded_center[0] - graded_center[2]).abs() < 12,
        "saturation=0 should desaturate red to monochrome: {graded_center:?}"
    );
    assert!(
        graded_corner[0] + 15 < graded_center[0],
        "vignette should darken corners relative to center: center={graded_center:?} corner={graded_corner:?}"
    );
}

#[test]
fn particle_system_fire_and_sparks_render_into_viewport() {
    use rndr_motion::{ParticleEmitter, ParticleSystem};

    let mut system = ParticleSystem::new();
    let fire = system.add_emitter(ParticleEmitter::fire(Vec3::ZERO));
    let sparks = system.add_emitter(ParticleEmitter::sparks_shower(Vec3::new(0.0, 0.2, 0.0)));
    system.burst(fire, 40);
    system.burst(sparks, 40);
    for _ in 0..10 {
        system.step(1.0 / 60.0);
    }
    assert!(system.active_count() > 20);

    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.light = Light {
            intensity: 0.0,
            ambient: 0.0,
            ..Light::default()
        };
        scene.camera = OrbitCamera {
            target: Vec3::new(0.0, 0.4, 0.0),
            yaw: 0.0,
            pitch: 0.1,
            distance: 3.2,
            ..OrbitCamera::default()
        };
        system.emit_sparks(&mut scene.sparks);
    }
    let img = stage.draw();
    let mut glowing_pixels = 0usize;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let p = pixel(&img, x, y);
            if p[0] > 80 && p[0] > p[2] + 20 {
                glowing_pixels += 1;
            }
        }
    }
    assert!(
        glowing_pixels > 40,
        "fire & spark particles should glow warmly in viewport: {glowing_pixels}"
    );
}

#[test]
fn sculpted_catmull_clark_mesh_renders_through_glb_pipeline() {
    use rndr_motion::{SculptBrush, SculptBrushKind, SculptMesh};

    let mut mesh = SculptMesh::subdivided_cube(1.4, 2);
    let brush = SculptBrush {
        kind: SculptBrushKind::Draw,
        extent: 0.55,
        strength: 0.35,
        falloff: 0.5,
        invert: false,
        symmetry_x: true,
    };
    mesh.begin_stroke();
    let touched = mesh.apply_brush(Vec3::new(0.45, 0.2, 0.45), Vec3::Z, Vec3::ZERO, &brush);
    assert!(touched > 0);

    let glb = mesh.to_glb(
        "SculptedHead",
        Color::rgb(0.86, 0.62, 0.42),
        Look {
            roughness: Some(0.35),
            ..Look::default()
        },
    );
    let imported = Arc::new(Model::read(glb).unwrap());

    let mut stage = Stage::new();
    let mut project = Project::default();
    project.add_model(imported, "Sculpted", Vec3::ZERO).unwrap();
    let mut scene = project.document().scene(
        0.0,
        OrbitCamera {
            target: Vec3::Y * 0.6,
            yaw: 0.3,
            pitch: 0.2,
            distance: 2.6,
            ..OrbitCamera::default()
        },
    );
    scene.sky = Some(Sky::new(SkyKind::Day));
    scene.light = SkyKind::Day.light();
    *stage.scene.lock().unwrap() = scene;

    let img = stage.draw();
    let center = pixel(&img, 64, 64);
    assert_eq!(center[3], 255);
    assert!(
        center[0] > 40 && center[0] > center[2],
        "sculpted Catmull-Clark GLB should render warmly in viewport: {center:?}"
    );
}

#[test]
fn sequencer_camera_rail_drives_scene_across_shots() {
    use rndr_motion::{
        CameraRail, CameraShot, CameraTarget, Ease, ScalarTrack, Sequencer, TRACK_EXPOSURE,
    };

    let mut seq = Sequencer::new(2.0);
    seq.add_shot(CameraShot {
        name: "Sweep".into(),
        start: 0.0,
        end: 2.0,
        rail: CameraRail::new(
            vec![
                Vec3::new(-3.0, 0.0, 3.0),
                Vec3::new(0.0, 0.0, 3.5),
                Vec3::new(3.0, 0.0, 3.0),
            ],
            false,
        ),
        target: CameraTarget::Fixed(Vec3::ZERO),
        fov_start_deg: 45.0,
        fov_end_deg: 45.0,
        focus_distance: None,
        ease: Ease::Linear,
    });
    let mut exp_track = ScalarTrack::new(TRACK_EXPOSURE);
    exp_track.add_key(0.0, 0.0, Ease::Linear);
    exp_track.add_key(2.0, 1.2, Ease::Linear);
    seq.add_scalar_track(exp_track);

    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.sky = Some(Sky::new(SkyKind::Day));
        scene.light = SkyKind::Day.light();
        scene.cubes = vec![
            Cube {
                position: Vec3::new(-1.5, 0.0, 0.0),
                color: RED,
                ..Cube::default()
            },
            Cube {
                position: Vec3::new(1.5, 0.0, 0.0),
                color: BLUE,
                ..Cube::default()
            },
        ];
    }

    seq.seek(0.0);
    seq.apply_to_scene(&mut stage.scene.lock().unwrap());
    let start_img = stage.draw();

    seq.seek(2.0);
    seq.apply_to_scene(&mut stage.scene.lock().unwrap());
    let end_img = stage.draw();

    assert_ne!(
        start_img.rgba, end_img.rgba,
        "sequencer camera rail and exposure track should visibly move and brighten the shot"
    );
}

#[test]
fn bloom_follows_postfx_toggle_without_stale_glow() {
    // Regression test for 252-2: toggling PostFX on and off must rebind bloom's source view
    // so bloom never freezes an old PostFX frame on screen or reads ungraded color.
    use rndr_motion::PostProcess;

    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.sky = None;
        scene.floor = Floor::None;
        scene.light = Light {
            intensity: 0.0,
            ambient: 0.0,
            ..Light::default()
        };
        scene.camera = OrbitCamera {
            target: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            distance: 5.0,
            ..OrbitCamera::default()
        };
        scene.cubes = vec![Cube {
            position: Vec3::new(-1.2, 0.0, 0.0),
            scale: Vec3::splat(0.7),
            color: RED,
            look: Look {
                glow: 4.0,
                ..Look::default()
            },
            ..Cube::default()
        }];
        scene.post = PostProcess {
            saturation: 0.0,
            ..PostProcess::neutral()
        };
    }
    // Frame 1: PostFX monochrome active — bloom must also be monochrome (reads PostFX output).
    let mono_img = stage.draw();
    let mono_halo = pixel(&mono_img, 42, 64);
    assert!(
        mono_halo[0] > 20 && (mono_halo[0] - mono_halo[2]).abs() < 12,
        "bloom under saturation=0 must be monochrome, not colored: {mono_halo:?}"
    );

    // Frame 2: Turn PostFX off and move a glowing BLUE cube to the far right (+1.8).
    // Bloom must rebind to the ungraded HDR target (bright blue on right, zero red/grey ghost on left).
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.post = PostProcess::neutral();
        scene.cubes[0].position = Vec3::new(1.8, 0.0, 0.0);
        scene.cubes[0].color = BLUE;
    }
    let off_img = stage.draw();
    let old_spot = pixel(&off_img, 36, 64);
    let new_spot = pixel(&off_img, 96, 64);
    assert!(
        old_spot[0] < 10 && old_spot[1] < 10,
        "turning PostFX off must not freeze old monochrome/red bloom on screen: old_spot={old_spot:?}"
    );
    assert!(
        new_spot[2] > new_spot[0] + 60,
        "bloom after turning PostFX off must reflect fresh blue cube on right: new_spot={new_spot:?}"
    );
}

#[test]
fn postfx_grades_ssr_reflections_and_height_fog() {
    // Regression test for 252-3: SSR reflections and height fog must pass through PostFX so
    // saturation=0 desaturates both and vignette darkens fogged corners.
    use rndr_motion::{Fog, PostProcess};

    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.sky = None;
        scene.floor = Floor::None;
        scene.ssr_strength = 0.9;
        scene.fog = Some(Fog {
            density: 0.06,
            height_falloff: 0.0,
            base_height: 0.0,
            inscattering: 0.0,
            color: Some(Color::rgb(0.2, 0.5, 1.0)),
            shafts: 0.0,
        });
        scene.camera = OrbitCamera {
            target: Vec3::new(0.0, 0.4, 0.0),
            yaw: 0.0,
            pitch: 0.35,
            distance: 4.2,
            ..OrbitCamera::default()
        };
        scene.cubes = vec![
            Cube {
                position: Vec3::new(0.0, -0.05, 0.0),
                scale: Vec3::new(8.0, 0.1, 8.0),
                color: Color::rgb(0.9, 0.9, 0.9),
                look: Look {
                    metallic: 1.0,
                    roughness: Some(0.04),
                    ..Look::default()
                },
                ..Cube::default()
            },
            Cube {
                position: Vec3::new(0.0, 1.4, -2.0),
                scale: Vec3::new(6.0, 2.8, 0.2),
                color: RED,
                look: Look {
                    glow: 1.5,
                    ..Look::default()
                },
                ..Cube::default()
            },
        ];
        scene.post = PostProcess {
            saturation: 0.0,
            vignette: 0.85,
            ..PostProcess::neutral()
        };
    }
    let img = stage.draw();
    let refl = pixel(&img, 64, 96);
    let fog_center = pixel(&img, 64, 20);
    let fog_corner = pixel(&img, 4, 4);
    assert!(
        (refl[0] - refl[2]).abs() < 12,
        "SSR reflection of red wall must be desaturated when saturation=0: {refl:?}"
    );
    assert!(
        (fog_center[0] - fog_center[2]).abs() < 12,
        "blue fog must be desaturated when saturation=0: {fog_center:?}"
    );
    assert!(
        fog_corner[0] + 10 < fog_center[0],
        "vignette must darken fogged corners: center={fog_center:?} corner={fog_corner:?}"
    );
}

#[test]
fn postfx_preserves_transparent_background_without_haze_or_hard_alpha_edge() {
    // Regression test for 252-4: with sky: None, lift and film grain must not brighten alpha-0
    // background pixels, and DoF must filter alpha together with RGB.
    use rndr_motion::PostProcess;

    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.sky = None;
        scene.floor = Floor::None;
        scene.cubes = vec![Cube {
            position: Vec3::ZERO,
            scale: Vec3::splat(0.8),
            color: RED,
            ..Cube::default()
        }];
        scene.post = PostProcess::vintage();
    }
    let vintage_img = stage.draw();
    let bg = pixel(&vintage_img, 4, 4);
    assert_eq!(
        bg,
        [0, 0, 0, 0],
        "Vintage lift/grain must leave empty sky:None background completely transparent: {bg:?}"
    );

    // Out-of-focus cube with heavy DoF over sky: None must never write RGB > 10 with alpha == 0.
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.post = PostProcess {
            dof_focus_distance: 20.0,
            dof_aperture: 1.5,
            dof_max_blur: 14.0,
            ..PostProcess::neutral()
        };
    }
    let dof_img = stage.draw();
    let mut bad_halo = 0usize;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let p = pixel(&dof_img, x, y);
            if p[3] == 0 && (p[0] > 8 || p[1] > 8 || p[2] > 8) {
                bad_halo += 1;
            }
        }
    }
    assert_eq!(
        bad_halo, 0,
        "DoF over transparent background must filter alpha with RGB (found {bad_halo} RGB>8 alpha=0 pixels)"
    );
}

#[test]
fn dof_keeps_focused_grid_floor_and_fire_sparks_sharp() {
    // Regression test for 252-5: grid lines and sparks at the focus plane must write depth into
    // depth_1x before PostFX so DoF does not blur them as 200-unit sky.
    use rndr_motion::{PostProcess, Spark, Speck};

    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.sky = None;
        scene.floor = Floor::None;
        scene.light = Light {
            intensity: 0.0,
            ambient: 0.0,
            ..Light::default()
        };
        scene.camera = OrbitCamera {
            target: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            distance: 3.0,
            ..OrbitCamera::default()
        };
        scene.sparks = vec![Spark {
            at: Vec3::ZERO,
            size: 0.14,
            color: Color::rgb(1.0, 0.5, 0.1),
            glow: 2.0,
            speck: Speck::Soft,
            turn: 0.0,
        }];
        scene.post = PostProcess::neutral();
    }
    let sharp_spark = stage.draw();
    let sharp_center = pixel(&sharp_spark, 64, 64);

    stage.scene.lock().unwrap().post = PostProcess {
        dof_focus_distance: 3.0,
        dof_aperture: 1.2,
        dof_max_blur: 14.0,
        ..PostProcess::neutral()
    };
    let dof_spark = stage.draw();
    let dof_center = pixel(&dof_spark, 64, 64);
    assert!(
        sharp_center[0] > 180 && dof_center[0] >= sharp_center[0] - 25,
        "focused spark at distance 3.0 must stay sharp under DoF, not smear away: sharp={sharp_center:?} dof={dof_center:?}"
    );

    // Now test the grid floor directly at the focus plane with sky: None.
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.sparks.clear();
        scene.floor = Floor::Grid;
        scene.light = Light::default();
        scene.camera = OrbitCamera {
            target: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.65,
            distance: 3.5,
            ..OrbitCamera::default()
        };
        scene.post = PostProcess::neutral();
    }
    let sharp_grid = stage.draw();
    stage.scene.lock().unwrap().post = PostProcess {
        dof_focus_distance: 3.5,
        dof_aperture: 1.0,
        dof_max_blur: 12.0,
        ..PostProcess::neutral()
    };
    let dof_grid = stage.draw();
    // Center pixel is right on the (0, 0, 0) major grid intersection at distance 3.5.
    let grid_sharp_px = pixel(&sharp_grid, 64, 64);
    let grid_dof_px = pixel(&dof_grid, 64, 64);
    assert!(
        (grid_dof_px[2] - grid_sharp_px[2]).abs() <= 15,
        "focused grid intersection at distance 3.5 must stay sharp under DoF: sharp={grid_sharp_px:?} dof={grid_dof_px:?}"
    );
}

#[test]
fn motion_blur_skips_smear_on_camera_cut() {
    // Regression test for 252-9: setting scene.camera_cut = true on a discontinuous camera jump
    // must use the current view_proj as prev_view_proj so the cut frame renders cleanly without smear.
    use rndr_motion::PostProcess;

    let mut stage = Stage::new();
    let cam_a = OrbitCamera {
        target: Vec3::ZERO,
        yaw: 0.0,
        pitch: 0.1,
        distance: 4.0,
        ..OrbitCamera::default()
    };
    let cam_b = OrbitCamera {
        target: Vec3::ZERO,
        yaw: 1.2,
        pitch: 0.1,
        distance: 4.0,
        ..OrbitCamera::default()
    };
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.sky = Some(Sky::new(SkyKind::Day));
        scene.light = SkyKind::Day.light();
        scene.floor = Floor::None;
        scene.camera = cam_b;
        scene.cubes = vec![Cube {
            position: Vec3::ZERO,
            scale: Vec3::new(0.25, 2.0, 0.25),
            color: RED,
            ..Cube::default()
        }];
        scene.post = PostProcess {
            motion_blur: 1.0,
            ..PostProcess::neutral()
        };
    }
    // Reference stationary frame at cam_b (drawn twice so prev == current).
    let _ = stage.draw();
    let stationary_b = stage.draw();

    // Now render cam_a, then jump to cam_b WITH camera_cut = true.
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.camera = cam_a;
        scene.camera_cut = false;
    }
    let _ = stage.draw();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.camera = cam_b;
        scene.camera_cut = true;
    }
    let cut_b = stage.draw();

    assert_eq!(
        cut_b.rgba, stationary_b.rgba,
        "cut frame with camera_cut=true must match stationary render without motion blur smear"
    );
}

#[test]
fn procedural_material_graph_bakes_and_renders_pbr_rusted_iron_and_bricks() {
    use rndr_motion::{MaterialGraph, PaintCanvas3d};

    let baked = MaterialGraph::rusted_iron().bake(64, 64).unwrap();
    let surface = Arc::new(PaintCanvas3d::from_baked(&baked));

    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.sky = Some(Sky::new(SkyKind::Day));
        scene.light = SkyKind::Day.light();
        scene.camera = OrbitCamera {
            target: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            distance: 2.3,
            ..OrbitCamera::default()
        };
        let mut cube = Cube::default();
        cube.surface_paint.insert(Face::Front, surface);
        scene.cubes = vec![cube];
    }

    // Material buffer must display spatial metallic (B) & roughness (G) contrast from rusted iron graph.
    stage.scene.lock().unwrap().view_mode = rndr_motion::ViewMode::Material;
    let mat = stage.draw();
    let (mut min_metal, mut max_metal) = (255i32, 0i32);
    for y in 40..88 {
        for x in 40..88 {
            let b = pixel(&mat, x, y)[2];
            min_metal = min_metal.min(b);
            max_metal = max_metal.max(b);
        }
    }
    assert!(
        max_metal - min_metal > 80,
        "rusted_iron material graph should produce wide GPU metallic variation: min={min_metal} max={max_metal}"
    );
}

#[test]
fn qem_lod_simplification_renders_cleanly_through_glb_pipeline() {
    use rndr_motion::{LodChain, SculptMesh};

    let hi = SculptMesh::subdivided_cube(1.4, 2);
    let chain = LodChain::from_sculpt_mesh(&hi, &[1.0, 0.4]);
    assert!(chain.levels[1].mesh.triangle_count() < chain.levels[0].mesh.triangle_count());

    let glb = chain.levels[1].mesh.to_glb(
        "LodMesh",
        Color::rgb(0.25, 0.55, 0.88),
        Look {
            metallic: 0.4,
            roughness: Some(0.35),
            ..Look::default()
        },
    );
    let imported = Arc::new(Model::read(glb).unwrap());

    let mut stage = Stage::new();
    let mut project = Project::default();
    project.add_model(imported, "Lod1", Vec3::ZERO).unwrap();
    let mut scene = project.document().scene(
        0.0,
        OrbitCamera {
            target: Vec3::Y * 0.6,
            yaw: 0.35,
            pitch: 0.2,
            distance: 2.6,
            ..OrbitCamera::default()
        },
    );
    scene.sky = Some(Sky::new(SkyKind::Day));
    scene.light = SkyKind::Day.light();
    *stage.scene.lock().unwrap() = scene;

    let img = stage.draw();
    let center = pixel(&img, 64, 64);
    assert_eq!(center[3], 255);
    assert!(
        center[2] > center[0] + 15,
        "QEM-simplified LOD1 blue mesh should render visibly: {center:?}"
    );
}

/// A white floor in the dark, seen from above, with a box over its left half when `box_at` says
/// where.
fn dark_room(stage: &Stage, box_at: Option<Vec3>, lights: Vec<rndr_motion::LocalLight>) {
    let mut scene = stage.scene.lock().unwrap();
    scene.light = Light {
        intensity: 0.0,
        ambient: 0.0,
        ..Light::default()
    };
    scene.ao_strength = 0.0;
    scene.camera = OrbitCamera {
        target: Vec3::ZERO,
        yaw: 0.0,
        pitch: 1.5,
        distance: 9.0,
        ..OrbitCamera::default()
    };
    let floor = Cube {
        position: Vec3::new(0.0, -0.1, 0.0),
        scale: Vec3::new(12.0, 0.2, 12.0),
        color: Color::WHITE,
        ..Cube::default()
    };
    let block = box_at.map(|position| Cube {
        position,
        scale: Vec3::splat(0.5),
        color: Color::BLACK,
        ..Cube::default()
    });
    scene.cubes = std::iter::once(floor).chain(block).collect();
    scene.lights = lights;
}

#[test]
fn an_off_camera_blocker_still_shadows_the_wall_under_a_local_light() {
    let mut stage = Stage::new();
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.light.ambient = 0.;
        scene.ao_strength = 0.;
        scene.lights.push(rndr_motion::LocalLight::point(
            Vec3::new(-4., 0., 3.5),
            Color::WHITE,
            80.,
            12.,
        ));
        scene.cubes.push(Cube {
            position: Vec3::NEG_Z,
            scale: Vec3::new(4., 4., 1.),
            color: Color::WHITE,
            ..Cube::default()
        });
    }
    let open = brightness(&stage.draw(), 64, 64);
    let mut scene = stage.scene.lock().unwrap();
    let position = Vec3::new(-2., 0., 1.5);
    let edge = position + Vec3::new(0.25, 0., -0.25);
    assert!(scene.camera.view_projection(1.).project_point3(edge).x < -1.);
    scene.cubes.push(Cube {
        position,
        scale: Vec3::splat(0.5),
        ..Default::default()
    });
    drop(scene);
    let dark = brightness(&stage.draw(), 64, 64);
    assert!(open > 30 && dark < open / 2, "lit {open}, blocked {dark}");
    stage.scene.lock().unwrap().cubes.pop();
    assert_eq!(brightness(&stage.draw(), 64, 64), open);
}

#[test]
fn what_is_in_the_way_of_a_lamp_a_spot_or_a_panel_casts_a_shadow() {
    use rndr_motion::LocalLight;

    let above = Vec3::new(0.0, 3.0, 0.0);
    let lights = [
        LocalLight::point(above, Color::WHITE, 20.0, 12.0),
        LocalLight::spot(above, Vec3::NEG_Y, Color::WHITE, 20.0, 12.0, 0.7, 0.9),
        // So wide that it needs maps all around.
        LocalLight::spot(above, Vec3::NEG_Y, Color::WHITE, 20.0, 12.0, 1.4, 1.5),
        LocalLight::area(above, Vec3::X, Vec3::Z, 0.3, 0.3, Color::WHITE, 60.0, 12.0),
        LocalLight::area(above, Vec3::Z, Vec3::X, 0.3, 0.3, Color::WHITE, 60.0, 12.0),
    ];
    // The box is to the right, so its shadow is farther to the right.
    let block = Vec3::new(0.7, 1.5, 0.0);
    let mut stage = Stage::new();
    let mut shine = 0;
    for light in lights {
        let mut brightness = |block, light| {
            dark_room(&stage, block, vec![light]);
            let image = stage.draw();
            // Past where the box is seen itself, and just as far on the other side.
            [89, 128 - 89].map(|x| pixel(&image, x, 64)[1])
        };
        let clear = brightness(None, light);
        if clear[0] < 10 {
            // A panel shines to one side.
            assert!(matches!(
                light.kind,
                rndr_motion::LocalLightKind::Area { .. }
            ));
            continue;
        }
        shine += 1;
        let [shaded, other] = brightness(Some(block), light);
        assert!(
            shaded * 4 < clear[0],
            "{shaded} of {clear:?} under {light:?}"
        );
        assert!((other - clear[1]).abs() < 4, "{other} of {clear:?}");
        let through = brightness(Some(block), light.without_shadows());
        assert!((through[0] - clear[0]).abs() < 4, "{through:?} {clear:?}");
    }
    assert_eq!(shine, 4);
}

#[test]
fn a_shadow_goes_along_and_a_lamp_is_not_in_its_own_way() {
    use rndr_motion::LocalLight;

    let above = Vec3::new(0.0, 3.0, 0.0);
    let lamp = LocalLight::point(above, Color::WHITE, 20.0, 12.0);
    let mut stage = Stage::new();
    dark_room(&stage, None, vec![lamp]);
    let clear = stage.draw();
    let bright = |image: &RgbaImage, x| pixel(image, x, 64)[1];
    let sides = [89, 39];

    // A box that goes from one side to the other, with the same maps.
    for (x, shaded) in [(0.7, 0), (-0.7, 1), (0.7, 0)] {
        dark_room(&stage, Some(Vec3::new(x, 1.5, 0.0)), vec![lamp]);
        let image = stage.draw();
        let [here, there] = [sides[shaded], sides[1 - shaded]];
        assert!(bright(&image, here) * 4 < bright(&clear, here));
        assert!((bright(&image, there) - bright(&clear, there)).abs() < 4);
    }

    // It hangs in a bulb, or in a shape that glows.
    let same = |stage: &mut Stage, what: &str| {
        let image = stage.draw();
        for x in sides {
            let apart = (bright(&image, x) - bright(&clear, x)).abs();
            assert!(apart < 4, "{what} holds the light back by {apart}");
        }
    };
    dark_room(&stage, Some(above), vec![lamp]);
    stage.scene.lock().unwrap().cubes[1].shape = Shape::Sphere;
    same(&mut stage, "a bulb");
    dark_room(&stage, Some(above - Vec3::Y * 0.3), vec![lamp]);
    stage.scene.lock().unwrap().cubes[1].look.glow = 1.0;
    same(&mut stage, "a panel that glows");
}

#[test]
fn nothing_has_specks_where_a_lamp_shines_along_it() {
    use rndr_motion::LocalLight;

    // A low lamp beside a wall, where its light goes flat over the floor.
    let lamp = LocalLight::point(Vec3::new(-4.0, 0.7, 0.0), Color::WHITE, 40.0, 16.0);
    let mut stage = Stage::new();
    let mut draw = |lamp| {
        dark_room(&stage, None, vec![lamp]);
        stage.draw()
    };
    let [with, without] = [lamp, lamp.without_shadows()].map(&mut draw);
    for y in 8..120 {
        for x in 8..120 {
            let [a, b] = [&with, &without].map(|image| pixel(image, x, y)[1]);
            assert!((a - b).abs() < 5, "{a} for {b} at {x} {y}");
        }
    }
}

/// Builds a minimal UV-mapped sphere `.glb` with explicit `TANGENT` (`VEC4`) and optional
/// glTF 2.0 material `extensions` / `extras` for Wave 3 PBR lobe GPU pixel verification.
fn build_wave3_sphere_glb(
    base_color: [f32; 4],
    metallic: f32,
    roughness: f32,
    extensions: Option<serde_json::Value>,
    extras: Option<serde_json::Value>,
) -> Vec<u8> {
    use std::f32::consts::{PI, TAU};

    let stacks = 12usize;
    let slices = 20usize;
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut tangents: Vec<[f32; 4]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();

    for i in 0..=stacks {
        let v = i as f32 / stacks as f32;
        let phi = v * PI;
        let (sp, cp) = phi.sin_cos();
        for j in 0..=slices {
            let u = j as f32 / slices as f32;
            let theta = u * TAU;
            let (st, ct) = theta.sin_cos();
            let n = Vec3::new(sp * ct, cp, sp * st).normalize();
            let t = Vec3::new(-st, 0.0, ct).normalize_or(Vec3::X);
            positions.push((n * 0.65).to_array());
            normals.push(n.to_array());
            uvs.push([u, v]);
            tangents.push([t.x, t.y, t.z, 1.0]);
        }
    }
    let row = (slices + 1) as u32;
    for i in 0..stacks as u32 {
        for j in 0..slices as u32 {
            let a = i * row + j;
            let b = a + 1;
            let c = (i + 1) * row + j;
            let d = c + 1;
            indices.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }

    let mut bin = Vec::new();
    let mut views = Vec::new();
    let mut push_view = |bytes: &[u8], target: u32| -> usize {
        let offset = bin.len();
        bin.extend_from_slice(bytes);
        bin.resize(bin.len().next_multiple_of(4), 0);
        views.push(serde_json::json!({
            "buffer": 0,
            "byteOffset": offset,
            "byteLength": bytes.len(),
            "target": target,
        }));
        views.len() - 1
    };

    let mut pos_bytes = Vec::with_capacity(positions.len() * 12);
    for p in &positions {
        for c in p {
            pos_bytes.extend_from_slice(&c.to_le_bytes());
        }
    }
    let mut norm_bytes = Vec::with_capacity(normals.len() * 12);
    for n in &normals {
        for c in n {
            norm_bytes.extend_from_slice(&c.to_le_bytes());
        }
    }
    let mut uv_bytes = Vec::with_capacity(uvs.len() * 8);
    for uv in &uvs {
        for c in uv {
            uv_bytes.extend_from_slice(&c.to_le_bytes());
        }
    }
    let mut tan_bytes = Vec::with_capacity(tangents.len() * 16);
    for t in &tangents {
        for c in t {
            tan_bytes.extend_from_slice(&c.to_le_bytes());
        }
    }
    let mut idx_bytes = Vec::with_capacity(indices.len() * 4);
    for idx in &indices {
        idx_bytes.extend_from_slice(&idx.to_le_bytes());
    }

    let pos_v = push_view(&pos_bytes, 34962);
    let norm_v = push_view(&norm_bytes, 34962);
    let uv_v = push_view(&uv_bytes, 34962);
    let tan_v = push_view(&tan_bytes, 34962);
    let idx_v = push_view(&idx_bytes, 34963);

    let mut mat = serde_json::Map::new();
    mat.insert("name".into(), serde_json::json!("Wave3Sphere"));
    mat.insert(
        "pbrMetallicRoughness".into(),
        serde_json::json!({
            "baseColorFactor": base_color,
            "metallicFactor": metallic,
            "roughnessFactor": roughness,
        }),
    );
    let mut used = Vec::new();
    if let Some(ext) = extensions {
        if let Some(obj) = ext.as_object() {
            for k in obj.keys() {
                used.push(k.clone());
            }
        }
        mat.insert("extensions".into(), ext);
    }
    if let Some(ex) = extras {
        mat.insert("extras".into(), ex);
    }

    let mut doc = serde_json::json!({
        "asset": { "version": "2.0" },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [{ "name": "Sphere", "mesh": 0 }],
        "meshes": [{
            "primitives": [{
                "attributes": {
                    "POSITION": 0,
                    "NORMAL": 1,
                    "TEXCOORD_0": 2,
                    "TANGENT": 3,
                },
                "indices": 4,
                "material": 0,
            }]
        }],
        "materials": [serde_json::Value::Object(mat)],
        "accessors": [
            { "bufferView": pos_v, "componentType": 5126, "count": positions.len(), "type": "VEC3", "min": [-0.65, -0.65, -0.65], "max": [0.65, 0.65, 0.65] },
            { "bufferView": norm_v, "componentType": 5126, "count": normals.len(), "type": "VEC3" },
            { "bufferView": uv_v, "componentType": 5126, "count": uvs.len(), "type": "VEC2" },
            { "bufferView": tan_v, "componentType": 5126, "count": tangents.len(), "type": "VEC4" },
            { "bufferView": idx_v, "componentType": 5125, "count": indices.len(), "type": "SCALAR" },
        ],
        "bufferViews": views,
        "buffers": [{ "byteLength": bin.len() }],
    });
    if !used.is_empty() {
        doc["extensionsUsed"] = serde_json::json!(used);
    }

    let mut json_bytes = serde_json::to_vec(&doc).unwrap();
    json_bytes.resize(json_bytes.len().next_multiple_of(4), b' ');
    let total_len = (12 + 8 + json_bytes.len() + 8 + bin.len()) as u32;
    let mut glb = Vec::with_capacity(total_len as usize);
    glb.extend_from_slice(b"glTF");
    glb.extend_from_slice(&2u32.to_le_bytes());
    glb.extend_from_slice(&total_len.to_le_bytes());
    glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"JSON");
    glb.extend_from_slice(&json_bytes);
    glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"BIN\0");
    glb.extend_from_slice(&bin);
    glb
}

#[test]
fn wave3_pbr_extensions_clearcoat_anisotropy_sheen_and_sss_render_distinct_lobes() {
    use rndr_motion::{Model, Skin};

    let render_sphere = |glb: Vec<u8>, light_dir: Vec3| -> RgbaImage {
        let model = Arc::new(Model::read(glb).expect("valid Wave 3 test GLB"));
        let mut stage = Stage::new();
        {
            let mut scene = stage.scene.lock().unwrap();
            scene.sky = None;
            scene.floor = Floor::None;
            scene.ao_strength = 0.0;
            scene.camera = OrbitCamera {
                target: Vec3::ZERO,
                yaw: 0.0,
                pitch: 0.0,
                distance: 2.2,
                ..OrbitCamera::default()
            };
            scene.light = Light {
                toward: light_dir.normalize(),
                color: Color::WHITE,
                intensity: 1.4,
                ambient: 0.08,
                ..Light::default()
            };
            scene.cubes = vec![Cube {
                shape: Shape::Bone,
                ..Cube::default()
            }];
            scene.skins = vec![Skin {
                model,
                bones: vec![0],
                morphs: Vec::new(),
            }];
        }
        stage.draw()
    };

    let avg_rgb = |img: &RgbaImage, x0: u32, y0: u32, x1: u32, y1: u32| -> [f32; 3] {
        let mut sum = [0.0f32; 3];
        let mut n = 0.0f32;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let p = pixel(img, x, y);
                if p[3] > 200 {
                    sum[0] += p[0] as f32;
                    sum[1] += p[1] as f32;
                    sum[2] += p[2] as f32;
                    n += 1.0;
                }
            }
        }
        assert!(n > 0.0, "expected opaque sphere pixels in region");
        [sum[0] / n, sum[1] / n, sum[2] / n]
    };

    // 1. Clearcoat (KHR_materials_clearcoat) adds sharp glossy highlight over matte dark paint.
    let base_matte = render_sphere(
        build_wave3_sphere_glb([0.08, 0.12, 0.25, 1.0], 0.0, 0.85, None, None),
        Vec3::new(0.15, 0.15, 1.0),
    );
    let coated = render_sphere(
        build_wave3_sphere_glb(
            [0.08, 0.12, 0.25, 1.0],
            0.0,
            0.85,
            Some(serde_json::json!({
                "KHR_materials_clearcoat": {
                    "clearcoatFactor": 1.0,
                    "clearcoatRoughnessFactor": 0.06,
                }
            })),
            None,
        ),
        Vec3::new(0.15, 0.15, 1.0),
    );
    let mut base_peak = 0i32;
    let mut coat_peak = 0i32;
    for y in 48..=80 {
        for x in 48..=80 {
            base_peak = base_peak.max(pixel(&base_matte, x, y)[0]);
            coat_peak = coat_peak.max(pixel(&coated, x, y)[0]);
        }
    }
    assert!(
        coat_peak > base_peak + 40,
        "clearcoat must add bright specular peak: base={base_peak}, coated={coat_peak}"
    );

    // 2. Charlie Cloth Sheen (KHR_materials_sheen) adds grazing colored velvet rim.
    let sheen = render_sphere(
        build_wave3_sphere_glb(
            [0.08, 0.12, 0.25, 1.0],
            0.0,
            0.85,
            Some(serde_json::json!({
                "KHR_materials_sheen": {
                    "sheenColorFactor": [0.95, 0.85, 0.35],
                    "sheenRoughnessFactor": 0.35,
                }
            })),
            None,
        ),
        Vec3::new(0.15, 0.15, 1.0),
    );
    let rim_avg_rgb = |img: &RgbaImage| -> [f32; 3] {
        let mut sum = [0.0f32; 3];
        let mut n = 0.0f32;
        for y in 20..=108 {
            for x in 20..=108 {
                let dx = x as f32 - 64.0;
                let dy = y as f32 - 64.0;
                let dist = dx.hypot(dy);
                let p = pixel(img, x, y);
                if (24.0..=36.0).contains(&dist) && p[3] > 200 {
                    sum[0] += p[0] as f32;
                    sum[1] += p[1] as f32;
                    sum[2] += p[2] as f32;
                    n += 1.0;
                }
            }
        }
        assert!(n > 0.0, "expected grazing rim pixels on sphere");
        [sum[0] / n, sum[1] / n, sum[2] / n]
    };
    let base_rim = rim_avg_rgb(&base_matte);
    let sheen_rim = rim_avg_rgb(&sheen);
    assert!(
        sheen_rim[0] > base_rim[0] + 10.0 && sheen_rim[1] > base_rim[1] + 8.0,
        "Charlie sheen must lift warm grazing rim tint: base={base_rim:?}, sheen={sheen_rim:?}"
    );

    // 3. Dual-Lobe Subsurface Scattering (extras.rndr_subsurface) warms back-lit terminator.
    let back_light = Vec3::new(0.4, 0.2, -0.9);
    let no_sss = render_sphere(
        build_wave3_sphere_glb([0.55, 0.50, 0.45, 1.0], 0.0, 0.65, None, None),
        back_light,
    );
    let with_sss = render_sphere(
        build_wave3_sphere_glb(
            [0.55, 0.50, 0.45, 1.0],
            0.0,
            0.65,
            None,
            Some(serde_json::json!({
                "rndr_subsurface": {
                    "strength": 1.0,
                    "color": [0.95, 0.15, 0.08],
                    "extent": 0.12,
                }
            })),
        ),
        back_light,
    );
    let no_sss_avg = avg_rgb(&no_sss, 40, 40, 88, 88);
    let sss_avg = avg_rgb(&with_sss, 40, 40, 88, 88);
    assert!(
        sss_avg[0] > no_sss_avg[0] + 20.0
            && (sss_avg[0] - sss_avg[2]) > (no_sss_avg[0] - no_sss_avg[2]) + 15.0,
        "dual-lobe SSS must add warm red back-scatter: plain={no_sss_avg:?}, sss={sss_avg:?}"
    );

    // 4. Anisotropic GGX (KHR_materials_anisotropy) rotates highlight distribution cleanly.
    let aniso_0 = render_sphere(
        build_wave3_sphere_glb(
            [0.80, 0.82, 0.85, 1.0],
            0.9,
            0.35,
            Some(serde_json::json!({
                "KHR_materials_anisotropy": {
                    "anisotropyStrength": 0.9,
                    "anisotropyRotation": 0.0,
                }
            })),
            None,
        ),
        Vec3::new(0.2, 0.3, 1.0),
    );
    let aniso_90 = render_sphere(
        build_wave3_sphere_glb(
            [0.80, 0.82, 0.85, 1.0],
            0.9,
            0.35,
            Some(serde_json::json!({
                "KHR_materials_anisotropy": {
                    "anisotropyStrength": 0.9,
                    "anisotropyRotation": std::f32::consts::FRAC_PI_2,
                }
            })),
            None,
        ),
        Vec3::new(0.2, 0.3, 1.0),
    );
    let mut diff_sum = 0i32;
    for y in 36..=92 {
        for x in 36..=92 {
            diff_sum += (pixel(&aniso_0, x, y)[0] - pixel(&aniso_90, x, y)[0]).abs();
        }
    }
    assert!(
        diff_sum > 2000,
        "rotating KHR_materials_anisotropy by 90 deg must reshape specular highlight (diff_sum={diff_sum})"
    );
}

#[test]
fn wave3_local_probes_volumetric_atmosphere_pcss_and_taa_render_and_reset_cleanly() {
    use rndr_motion::{LightProbe, Sky, SkyKind, TaaConfig, VolumetricAtmosphere};

    let mut stage = Stage::new();
    let setup_base = |stage: &Stage| {
        let mut scene = stage.scene.lock().unwrap();
        *scene = Scene3d {
            camera: OrbitCamera {
                target: Vec3::new(0.0, 0.8, 0.0),
                yaw: 0.35,
                pitch: 0.22,
                distance: 5.5,
                ..OrbitCamera::default()
            },
            light: Light {
                toward: Vec3::new(-0.55, 0.72, 0.42),
                color: Color::WHITE,
                intensity: 1.0,
                ambient: 0.05,
                ..Light::default()
            },
            floor: Floor::Plain,
            sky: Some(Sky::new(SkyKind::Day)),
            cubes: vec![
                // Ground slab
                Cube {
                    position: Vec3::new(0.0, -0.25, 0.0),
                    scale: Vec3::new(10.0, 0.5, 10.0),
                    color: Color::rgb(0.6, 0.6, 0.6),
                    ..Cube::default()
                },
                // Tall shadow caster / probe receiver
                Cube {
                    position: Vec3::new(0.0, 1.0, 0.0),
                    scale: Vec3::new(1.0, 2.0, 1.0),
                    color: Color::WHITE,
                    ..Cube::default()
                },
            ],
            ..Scene3d::default()
        };
    };

    setup_base(&stage);
    let baseline = stage.draw();

    // 1. Local SH Probe tints cube irradiance cleanly inside its influence box.
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.probes = vec![LightProbe::interior_box(
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(3.0, 3.0, 3.0),
            [0.95, 0.12, 0.90],
            [0.65, 0.08, 0.60],
            [0.85, 0.10, 0.80],
        )];
    }
    let probed = stage.draw();
    let base_c = pixel(&baseline, 64, 64);
    let probe_c = pixel(&probed, 64, 64);
    assert!(
        probe_c[0] > base_c[0] + 15 && probe_c[2] > base_c[2] + 15,
        "local magenta SH probe must tint lit cube: base={base_c:?}, probed={probe_c:?}"
    );

    // 2. Opt-in Volumetric Clouds & Ground Mist visibly transform sky + valley haze.
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.probes.clear();
        scene.volumetrics = Some(VolumetricAtmosphere::open_world_epic());
    }
    let vol_img = stage.draw();
    let mut vol_diff = 0i32;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let a = pixel(&baseline, x, y);
            let b = pixel(&vol_img, x, y);
            vol_diff += (a[0] - b[0]).abs() + (a[1] - b[1]).abs() + (a[2] - b[2]).abs();
        }
    }
    assert!(
        vol_diff > 15_000,
        "VolumetricAtmosphere::open_world_epic must visibly render clouds & mist (vol_diff={vol_diff})"
    );

    // 3. Opt-in PCSS soft penumbra shadows render cleanly across shadow transitions.
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.volumetrics = None;
        scene.soft_penumbra = 2.0;
    }
    let pcss_img = stage.draw();
    let mut pcss_diff = 0i32;
    for y in 64..SIZE {
        for x in 0..SIZE {
            pcss_diff += (pixel(&baseline, x, y)[0] - pixel(&pcss_img, x, y)[0]).abs();
        }
    }
    assert!(
        pcss_diff > 200,
        "PCSS soft_penumbra=2.0 must alter shadow penumbra profile vs default 5x5 PCF (diff={pcss_diff})"
    );

    // 4. Opt-in 16-phase Halton TAA accumulates smoothly over multiple frames and handles camera_cut.
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.soft_penumbra = 0.0;
        scene.taa = Some(TaaConfig::default());
    }
    let taa_f1 = stage.draw();
    let taa_f2 = stage.draw();
    let taa_f3 = stage.draw();
    assert_eq!(pixel(&taa_f1, 64, 64)[3], 255);
    assert_eq!(pixel(&taa_f3, 64, 64)[3], 255);
    assert!(
        (pixel(&taa_f2, 64, 64)[0] - pixel(&taa_f3, 64, 64)[0]).abs() < 20,
        "static TAA frames must remain stable: f2={:?} f3={:?}",
        pixel(&taa_f2, 64, 64),
        pixel(&taa_f3, 64, 64)
    );
    {
        let mut scene = stage.scene.lock().unwrap();
        scene.camera_cut = true;
    }
    let taa_cut = stage.draw();
    assert_eq!(pixel(&taa_cut, 64, 64)[3], 255);

    // 5. Turning all Wave 3 features back off restores byte-identical Fold baseline pixels!
    setup_base(&stage);
    let restored = stage.draw();
    assert_eq!(
        baseline.rgba, restored.rgba,
        "disabling Wave 3 opt-in features must restore byte-identical default RNDR Fold rendering"
    );
}

#[test]
fn taa_moving_skinned_character_stationary_camera_has_zero_ghost_trails() {
    use rndr_motion::TaaConfig;

    let model = Arc::new(Model::read(person::glb()).unwrap());
    let mut project = Project::default();
    project.add_model(model, "Runner", Vec3::ZERO).unwrap();

    // Completely fixed stationary camera observing the character sprint across the frame.
    let camera = OrbitCamera {
        target: Vec3::new(0.0, 0.9, 0.0),
        yaw: 0.0,
        pitch: 0.05,
        distance: 6.0,
        ..OrbitCamera::default()
    };
    let base_scene = project.document().scene(0.0, camera);
    let skin_bones = base_scene.skins[0].bones.clone();

    let build_scene = |x_offset: f32, taa: Option<TaaConfig>| -> Scene3d {
        let mut scene = base_scene.clone();
        scene.floor = Floor::None;
        scene.sky = None;
        scene.ao_strength = 0.0;
        scene.taa = taa;
        scene.light = Light {
            toward: Vec3::new(0.3, 0.6, 0.8).normalize(),
            intensity: 0.9,
            ambient: 0.45,
            ..Light::default()
        };
        for &b in &skin_bones {
            scene.cubes[b].position.x += x_offset;
        }
        // High-contrast clean slate-green backdrop behind the crimson character.
        scene.cubes.push(Cube {
            position: Vec3::new(0.0, 0.9, -3.0),
            scale: Vec3::new(16.0, 10.0, 0.2),
            color: Color::rgb(0.18, 0.42, 0.34),
            ..Cube::default()
        });
        scene
    };

    let project_px = |world: Vec3| -> (i32, i32) {
        let ndc = camera.view_projection(1.0).project_point3(world);
        (
            ((0.5 + ndc.x * 0.5) * SIZE as f32).round() as i32,
            ((0.5 - ndc.y * 0.5) * SIZE as f32).round() as i32,
        )
    };

    // 1. Clean no-TAA ground truth at the final position x = +1.5.
    let mut gt_stage = Stage::new();
    *gt_stage.scene.lock().unwrap() = build_scene(1.5, None);
    let ground_truth = gt_stage.draw();

    // 2. TAA-enabled run: warm up 4 frames at x = -1.2, then sprint across the frame!
    let mut taa_stage = Stage::new();
    let taa_cfg = Some(TaaConfig::default());
    for _ in 0..4 {
        *taa_stage.scene.lock().unwrap() = build_scene(-1.2, taa_cfg);
        let _ = taa_stage.draw();
    }
    let mut final_taa = None;
    for x in [-0.5_f32, 0.2, 0.9, 1.5] {
        *taa_stage.scene.lock().unwrap() = build_scene(x, taa_cfg);
        final_taa = Some(taa_stage.draw());
    }
    let taa_img = final_taa.expect("final TAA frame rendered");

    // 3. Inspect disoccluded wake at frames t-2 (x = +0.2) and t-1 (x = +0.9):
    // must match clean no-TAA background with ZERO crimson ghost trail!
    let mut max_wake_delta = 0i32;
    let mut sum_wake_delta = 0i64;
    let mut wake_samples = 0i64;
    for wake_x in [0.2_f32, 0.9] {
        let (cx, cy) = project_px(Vec3::new(wake_x, 1.0, 0.0));
        for dy in -10..=10 {
            for dx in -5..=5 {
                let x = (cx + dx).clamp(0, SIZE as i32 - 1) as u32;
                let y = (cy + dy).clamp(0, SIZE as i32 - 1) as u32;
                let a = pixel(&taa_img, x, y);
                let b = pixel(&ground_truth, x, y);
                for ch in 0..3 {
                    let d = (a[ch] - b[ch]).abs();
                    max_wake_delta = max_wake_delta.max(d);
                    sum_wake_delta += i64::from(d);
                }
                wake_samples += 3;
            }
        }
    }
    let mean_wake_delta = sum_wake_delta as f64 / wake_samples as f64;
    assert!(
        max_wake_delta < 8 && mean_wake_delta < 2.0,
        "moving skinned character under stationary camera must leave zero TAA ghost trails in wake: max_delta={max_wake_delta}, mean_delta={mean_wake_delta:.3}"
    );

    // 4. Inspect current moving silhouette at x = +1.5: vivid crimson torso with no background fade.
    let (fg_x, fg_y) = project_px(Vec3::new(1.5, 1.15, 0.0));
    let mut best_red_excess = i32::MIN;
    let mut best_fg = [0i32; 4];
    for dy in -4..=4 {
        for dx in -3..=3 {
            let x = (fg_x + dx).clamp(0, SIZE as i32 - 1) as u32;
            let y = (fg_y + dy).clamp(0, SIZE as i32 - 1) as u32;
            let p = pixel(&taa_img, x, y);
            let excess = p[0] - p[1].max(p[2]);
            if excess > best_red_excess {
                best_red_excess = excess;
                best_fg = p;
            }
        }
    }
    assert!(
        best_fg[0] > 140 && best_red_excess > 60,
        "moving skinned character silhouette at x=+1.5 must stay vivid crimson without smearing: best_fg={best_fg:?} (red_excess={best_red_excess})"
    );
}

fn build_textured_lod_sphere_glb(
    stacks: usize,
    slices: usize,
    tex_side: u32,
    tint: [u8; 4],
) -> Vec<u8> {
    use std::f32::consts::{PI, TAU};

    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();

    for i in 0..=stacks {
        let v = i as f32 / stacks as f32;
        let phi = v * PI;
        let (sp, cp) = phi.sin_cos();
        for j in 0..=slices {
            let u = j as f32 / slices as f32;
            let theta = u * TAU;
            let (st, ct) = theta.sin_cos();
            let n = Vec3::new(sp * ct, cp, sp * st).normalize();
            positions.push((n * 0.65).to_array());
            normals.push(n.to_array());
            uvs.push([u, v]);
        }
    }
    let row = (slices + 1) as u32;
    for i in 0..stacks as u32 {
        for j in 0..slices as u32 {
            let a = i * row + j;
            let b = a + 1;
            let c = (i + 1) * row + j;
            let d = c + 1;
            indices.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }

    let mut rgba = Vec::with_capacity((tex_side * tex_side * 4) as usize);
    for y in 0..tex_side {
        for x in 0..tex_side {
            let checker = ((x / 4 + y / 4) % 2) as u8;
            rgba.push(tint[0].saturating_sub(checker * 30));
            rgba.push(tint[1].saturating_sub(checker * 30));
            rgba.push(tint[2].saturating_sub(checker * 30));
            rgba.push(tint[3]);
        }
    }
    let png = rndr_render::encode_png(&RgbaImage {
        width: tex_side,
        height: tex_side,
        rgba,
    })
    .expect("encode test PNG");

    let mut bin = Vec::new();
    let mut views = Vec::new();
    let mut push_view = |bytes: &[u8], target: Option<u32>| -> usize {
        let offset = bin.len();
        bin.extend_from_slice(bytes);
        bin.resize(bin.len().next_multiple_of(4), 0);
        let mut v = serde_json::json!({
            "buffer": 0,
            "byteOffset": offset,
            "byteLength": bytes.len(),
        });
        if let Some(t) = target {
            v["target"] = serde_json::json!(t);
        }
        views.push(v);
        views.len() - 1
    };

    let mut pos_bytes = Vec::with_capacity(positions.len() * 12);
    for p in &positions {
        for c in p {
            pos_bytes.extend_from_slice(&c.to_le_bytes());
        }
    }
    let mut norm_bytes = Vec::with_capacity(normals.len() * 12);
    for n in &normals {
        for c in n {
            norm_bytes.extend_from_slice(&c.to_le_bytes());
        }
    }
    let mut uv_bytes = Vec::with_capacity(uvs.len() * 8);
    for uv in &uvs {
        for c in uv {
            uv_bytes.extend_from_slice(&c.to_le_bytes());
        }
    }
    let mut idx_bytes = Vec::with_capacity(indices.len() * 4);
    for idx in &indices {
        idx_bytes.extend_from_slice(&idx.to_le_bytes());
    }

    let pos_v = push_view(&pos_bytes, Some(34962));
    let norm_v = push_view(&norm_bytes, Some(34962));
    let uv_v = push_view(&uv_bytes, Some(34962));
    let idx_v = push_view(&idx_bytes, Some(34963));
    let img_v = push_view(&png, None);

    let doc = serde_json::json!({
        "asset": { "version": "2.0" },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [{ "name": "LodSphere", "mesh": 0 }],
        "meshes": [{
            "primitives": [{
                "attributes": {
                    "POSITION": 0,
                    "NORMAL": 1,
                    "TEXCOORD_0": 2,
                },
                "indices": 3,
                "material": 0,
            }]
        }],
        "materials": [{
            "name": "TexturedLod",
            "pbrMetallicRoughness": {
                "baseColorTexture": { "index": 0 },
                "metallicFactor": 0.1,
                "roughnessFactor": 0.6,
            }
        }],
        "textures": [{ "source": 0 }],
        "images": [{ "bufferView": img_v, "mimeType": "image/png" }],
        "accessors": [
            { "bufferView": pos_v, "componentType": 5126, "count": positions.len(), "type": "VEC3", "min": [-0.65, -0.65, -0.65], "max": [0.65, 0.65, 0.65] },
            { "bufferView": norm_v, "componentType": 5126, "count": normals.len(), "type": "VEC3" },
            { "bufferView": uv_v, "componentType": 5126, "count": uvs.len(), "type": "VEC2" },
            { "bufferView": idx_v, "componentType": 5125, "count": indices.len(), "type": "SCALAR" },
        ],
        "bufferViews": views,
        "buffers": [{ "byteLength": bin.len() }],
    });

    let mut json_bytes = serde_json::to_vec(&doc).unwrap();
    json_bytes.resize(json_bytes.len().next_multiple_of(4), b' ');
    let total_len = (12 + 8 + json_bytes.len() + 8 + bin.len()) as u32;
    let mut glb = Vec::with_capacity(total_len as usize);
    glb.extend_from_slice(b"glTF");
    glb.extend_from_slice(&2u32.to_le_bytes());
    glb.extend_from_slice(&total_len.to_le_bytes());
    glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"JSON");
    glb.extend_from_slice(&json_bytes);
    glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"BIN\0");
    glb.extend_from_slice(&bin);
    glb
}

#[test]
fn viewport_skin_gpu_cache_uploads_swaps_lod_and_evicts_to_zero() {
    use std::sync::Mutex;

    use rndr_motion::{ResidentSkinStats, Skin};
    use rndr_render::{EffectContext, GpuEffect};

    struct ObservedViewport(Arc<Mutex<Viewport>>);
    impl GpuEffect for ObservedViewport {
        fn draw(&mut self, cx: &mut EffectContext<'_>) {
            self.0.lock().unwrap().draw(cx);
        }
    }

    let scene = SharedScene::default();
    {
        let mut s = scene.lock().unwrap();
        s.floor = Floor::None;
        s.sky = None;
        s.camera = OrbitCamera {
            target: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            distance: 2.5,
            ..OrbitCamera::default()
        };
        s.cubes.push(Cube {
            shape: Shape::Bone,
            ..Cube::default()
        });
    }

    let viewport = Arc::new(Mutex::new(Viewport::new(Arc::clone(&scene))));
    assert_eq!(
        viewport.lock().unwrap().resident_skin_stats(),
        ResidentSkinStats::default(),
        "before first draw, GPU skin residency must be zero"
    );

    let mut app = App::new();
    {
        let world = app.world_mut();
        world.insert_resource(WindowArea::new(SIZE as f32, SIZE as f32));
        let mut effects = GpuEffects::new();
        effects.insert(1, ObservedViewport(Arc::clone(&viewport)));
        world.insert_resource(effects);
        world.spawn((
            Layout {
                width: Size::Fill,
                height: Size::Fill,
                ..Layout::column()
            },
            EffectSlot::new(1),
        ));
    }
    let mut gpu = Exporter::new().expect("a graphics adapter");
    let mut render = || {
        app.update();
        let frame = rndr_paint::frame(&mut app);
        gpu.render_frame(Some(app.world()), &frame, SIZE, SIZE, 1.0)
            .unwrap()
    };

    let lod0 = Arc::new(
        Model::read(build_textured_lod_sphere_glb(
            16,
            24,
            64,
            [230, 80, 70, 255],
        ))
        .expect("valid LOD0 GLB"),
    );
    let lod1 = Arc::new(
        Model::read(build_textured_lod_sphere_glb(
            6,
            10,
            16,
            [70, 190, 230, 255],
        ))
        .expect("valid LOD1 GLB"),
    );

    // 1. Upload high-detail textured LOD0 model and verify real GPU residency telemetry.
    scene.lock().unwrap().skins = vec![Skin {
        model: Arc::clone(&lod0),
        bones: vec![0],
        morphs: Vec::new(),
    }];
    let img0 = render();
    assert_eq!(pixel(&img0, 64, 64)[3], 255, "LOD0 sphere must render");
    let stats_lod0 = viewport.lock().unwrap().resident_skin_stats();
    assert_eq!(stats_lod0.loaded_model_count, 1);
    assert_eq!(stats_lod0.loaded_piece_count, 1);
    assert_eq!(stats_lod0.loaded_triangle_count, 16 * 24 * 2);
    assert!(
        stats_lod0.loaded_texture_count >= 1,
        "LOD0 must upload its embedded PBR texture: {stats_lod0:?}"
    );
    assert!(
        stats_lod0.loaded_gpu_bytes > 16_000,
        "LOD0 GPU bytes must include vertex/index/mipmapped texture uploads: {stats_lod0:?}"
    );

    // 2. Swap to coarser textured LOD1 model: LOD0 buffers & textures must be genuinely evicted.
    scene.lock().unwrap().skins = vec![Skin {
        model: Arc::clone(&lod1),
        bones: vec![0],
        morphs: Vec::new(),
    }];
    let img1 = render();
    assert_eq!(pixel(&img1, 64, 64)[3], 255, "LOD1 sphere must render");
    let stats_lod1 = viewport.lock().unwrap().resident_skin_stats();
    assert_eq!(stats_lod1.loaded_model_count, 1);
    assert_eq!(stats_lod1.loaded_piece_count, 1);
    assert_eq!(stats_lod1.loaded_triangle_count, 6 * 10 * 2);
    assert!(
        stats_lod1.loaded_triangle_count < stats_lod0.loaded_triangle_count,
        "LOD1 triangle count must strictly decrease: {stats_lod1:?} vs {stats_lod0:?}"
    );
    assert!(
        stats_lod1.loaded_texture_count >= 1,
        "LOD1 must upload its own texture: {stats_lod1:?}"
    );
    assert!(
        stats_lod1.loaded_gpu_bytes < stats_lod0.loaded_gpu_bytes,
        "swapping LOD0 -> LOD1 must evict LOD0 GPU buffers and textures: {stats_lod1:?} vs {stats_lod0:?}"
    );

    // 3. Remove all skins and render: GPU residency must drop cleanly back to 0 bytes.
    scene.lock().unwrap().skins.clear();
    let _ = render();
    let stats_evicted = viewport.lock().unwrap().resident_skin_stats();
    assert_eq!(
        stats_evicted,
        ResidentSkinStats {
            loaded_model_count: 0,
            loaded_piece_count: 0,
            loaded_triangle_count: 0,
            loaded_texture_count: 0,
            loaded_gpu_bytes: 0,
        },
        "clearing scene.skins must evict all GPU skin buffers and textures to 0 bytes"
    );
}

fn maybe_dump_wave1_png(name: &str, image: &rndr_render::RgbaImage) {
    if let Ok(dir) = std::env::var("RNDR_DUMP_WAVE1_PROOFS_DIR") {
        let path = std::path::Path::new(&dir);
        let _ = std::fs::create_dir_all(path);
        if let Ok(png) = rndr_render::encode_png(image) {
            let _ = std::fs::write(path.join(name), png);
        }
    }
}

#[test]
fn terrain_pbr_height_blend_cobblestone_and_triplanar_cliffs_render_and_restore_fold() {
    use rndr_motion::{Terrain, TerrainMaterialStack};

    const W: u32 = 384;
    const H: u32 = 216;

    // Sculpt a sloped CRPG road crossing grassy ground toward a steep stratified cliff ridge.
    let res = 64u32;
    let size = 32.0_f32;
    let mut heights = Vec::with_capacity((res * res) as usize);
    for gz in 0..res {
        let z = ((gz as f32) / ((res - 1) as f32) - 0.5) * size;
        for gx in 0..res {
            let x = ((gx as f32) / ((res - 1) as f32) - 0.5) * size;
            // Gentle undulating valley floor + steep cliff shelf along z < -4.0.
            let gentle = 0.28 * (x * 0.22).sin() * (z * 0.18).cos();
            let cliff = if z < -3.5 {
                ((-3.5 - z) * 0.95).clamp(0.0, 6.2)
            } else {
                0.0
            };
            let boulder_mound = 2.4 * (-((x - 5.5).powi(2) + (z + 2.5).powi(2)) / 8.0).exp();
            heights.push(gentle + cliff + boulder_mound);
        }
    }

    let base_terrain = Terrain {
        size,
        resolution: res,
        height_scale: 6.5,
        rock_slope: 0.26,
        snow_height: 20.0,
        heights: Some(heights),
        ..Terrain::default()
    };

    let mut stack = TerrainMaterialStack::crpg_coastal_village(128);
    stack.splat = rndr_motion::TerrainSplatMap::from_terrain_rules(&base_terrain, 128);
    stack.splat.paint_polyline_road(
        size,
        &[[-10.0, 8.0], [-3.0, 4.0], [2.5, 1.5], [10.0, -1.5]],
        2.1,
        1.4,
        2, // Cobblestone
        1, // SandyDirt border + height-blended crevices
    );
    stack
        .splat
        .paint_circle(size, [-1.0, 3.0], 3.2, 1.2, 2, 0.92);

    let pbr_terrain = base_terrain.clone().with_materials(stack);

    let make_scene = |terrain: Terrain| Scene3d {
        camera: OrbitCamera {
            target: Vec3::new(0.0, 1.1, 1.0),
            yaw: 0.35,
            pitch: 0.62,
            distance: 11.5,
            ..OrbitCamera::default()
        },
        light: Light {
            toward: Vec3::new(-0.48, 0.72, 0.50).normalize(),
            color: Color::rgb(1.0, 0.96, 0.88),
            intensity: 1.4,
            ambient: 0.14,
            ..Light::default()
        },
        floor: Floor::None,
        sky: Some(Sky::new(SkyKind::Day)),
        terrain: Some(terrain),
        ao_strength: 0.5,
        camera_cut: true,
        ..Scene3d::default()
    };

    let shared = SharedScene::default();
    let mut app = App::new();
    {
        let world = app.world_mut();
        world.insert_resource(WindowArea::new(W as f32, H as f32));
        let mut effects = GpuEffects::new();
        effects.insert(1, Viewport::new(Arc::clone(&shared)));
        world.insert_resource(effects);
        world.spawn((
            Layout {
                width: Size::Fill,
                height: Size::Fill,
                ..Layout::column()
            },
            EffectSlot::new(1),
        ));
    }

    let mut gpu = Exporter::new().expect("headless Vulkan exporter");
    let mut render = |scene: Scene3d| -> rndr_render::RgbaImage {
        *shared.lock().unwrap() = scene;
        app.update();
        let frame = rndr_paint::frame(&mut app);
        gpu.render_frame(Some(app.world()), &frame, W, H, 1.0)
            .unwrap()
    };

    let legacy_a = render(make_scene(base_terrain.clone()));
    maybe_dump_wave1_png("wave1_terrain_legacy.png", &legacy_a);

    let pbr_img = render(make_scene(pbr_terrain));
    maybe_dump_wave1_png("wave1_terrain_pbr_cobble_cliff.png", &pbr_img);

    let legacy_b = render(make_scene(base_terrain));

    // 1. Disabling materials restores exact byte-for-byte Fold/legacy terrain output.
    assert_eq!(
        legacy_a.rgba, legacy_b.rgba,
        "clearing terrain.materials must restore byte-identical legacy terrain output"
    );

    // 2. PBR layered terrain must produce strong visible surface contrast and clear delta vs legacy.
    let (leg_px, rem0) = legacy_a.rgba.as_chunks::<4>();
    let (pbr_px, rem1) = pbr_img.rgba.as_chunks::<4>();
    assert!(rem0.is_empty() && rem1.is_empty());

    let mut changed = 0usize;
    let mut diff_sum = 0u64;
    let mut road_lum_sum = 0.0_f64;
    let mut road_lum_sq = 0.0_f64;
    let mut road_samples = 0usize;
    for y in (H / 4)..(H * 9 / 10) {
        for x in (W / 6)..(W * 5 / 6) {
            let idx = (y * W + x) as usize;
            let [r0, g0, b0, _] = leg_px[idx];
            let [r1, g1, b1, _] = pbr_px[idx];
            let d = u64::from(r0.abs_diff(r1))
                + u64::from(g0.abs_diff(g1))
                + u64::from(b0.abs_diff(b1));
            if d > 12 {
                changed += 1;
            }
            diff_sum += d;
            let lum = 0.2126 * f64::from(r1) + 0.7152 * f64::from(g1) + 0.0722 * f64::from(b1);
            road_lum_sum += lum;
            road_lum_sq += lum * lum;
            road_samples += 1;
        }
    }
    let mean = road_lum_sum / road_samples as f64;
    let stddev = (road_lum_sq / road_samples as f64 - mean * mean)
        .max(0.0)
        .sqrt();
    assert!(
        changed > 5_000 && diff_sum > 250_000,
        "PBR cobblestone/cliff terrain must visibly differ from legacy vertex-color terrain (changed={changed}, diff_sum={diff_sum})"
    );
    assert!(
        stddev > 12.0,
        "PBR height-blended terrain must exhibit crisp stone/crevice/cliff micro-contrast (stddev={stddev:.2})"
    );
}

#[test]
fn water_tropical_cove_renders_absorption_foam_caustics_wet_sand_and_restores_fold() {
    use rndr_motion::{Terrain, TerrainMaterialStack, WaterSurface};

    const W: u32 = 384;
    const H: u32 = 216;

    // Build a sunlit sandy coastal cove sloping from +2.4m beach (right/top) down to -4.2m basin (left/bottom).
    let res = 64u32;
    let size = 36.0_f32;
    let mut heights = Vec::with_capacity((res * res) as usize);
    for gz in 0..res {
        let z = ((gz as f32) / ((res - 1) as f32) - 0.5) * size;
        for gx in 0..res {
            let x = ((gx as f32) / ((res - 1) as f32) - 0.5) * size;
            // Diagonal beach shoreline running through origin with a shallow sandy shelf + rocky outcrop.
            let shore_dist = (x * 0.65 - z * 0.55) + 1.2 * (z * 0.18).sin();
            let base_y = (shore_dist * 0.24).clamp(-4.2, 2.8);
            // Emergent sea boulder right in the shallow turquoise zone to catch shoreline foam!
            let boulder = 2.4 * (-((x + 3.2).powi(2) + (z - 1.5).powi(2)) / 2.2).exp();
            // Submerged reef rock in the shallows to catch caustics!
            let reef = 0.9 * (-((x + 0.8).powi(2) + (z + 2.8).powi(2)) / 3.5).exp();
            heights.push(base_y + boulder + reef);
        }
    }

    let mut cove_terrain = Terrain {
        size,
        resolution: res,
        height_scale: 4.5,
        rock_slope: 0.34,
        snow_height: 20.0,
        heights: Some(heights),
        ..Terrain::default()
    };
    let mut cove_stack = TerrainMaterialStack::coastal_beach_cove(128);
    // Paint warm beach sand across the cove floor and shoreline, keeping grassy bluff on high right bank.
    cove_stack.splat = rndr_motion::TerrainSplatMap::uniform(128, [0.0, 1.0, 0.0, 0.0]);
    cove_stack
        .splat
        .paint_circle(size, [11.0, -9.0], 11.0, 5.0, 0, 0.95);
    cove_terrain = cove_terrain.with_materials(cove_stack);

    let make_scene = |water: Option<WaterSurface>| {
        let mut scene = Scene3d {
            camera: OrbitCamera {
                target: Vec3::new(-0.5, 0.0, 0.5),
                yaw: 0.25,
                pitch: 0.68,
                distance: 15.5,
                ..OrbitCamera::default()
            },
            light: Light {
                toward: Vec3::new(0.45, 0.78, 0.42).normalize(),
                color: Color::rgb(1.0, 0.97, 0.90),
                intensity: 1.45,
                ambient: 0.16,
                ..Light::default()
            },
            floor: Floor::None,
            sky: Some(Sky::new(SkyKind::Day)),
            terrain: Some(cove_terrain.clone()),
            water,
            ao_strength: 0.45,
            camera_cut: true,
            ..Scene3d::default()
        };
        // Wooden dock pier posts jutting over the shallow cove water.
        for i in 0..4 {
            let px = -5.5 + i as f32 * 2.4;
            scene.cubes.push(Cube {
                position: Vec3::new(px, -0.35, -2.5),
                scale: Vec3::new(0.26, 2.2, 0.26),
                color: Color::rgb(0.34, 0.25, 0.18),
                ..Cube::default()
            });
        }
        scene.cubes.push(Cube {
            position: Vec3::new(-1.9, 0.65, -2.5),
            scale: Vec3::new(8.2, 0.18, 2.2),
            color: Color::rgb(0.44, 0.35, 0.26),
            ..Cube::default()
        });
        scene
    };

    let shared = SharedScene::default();
    let mut app = App::new();
    {
        let world = app.world_mut();
        world.insert_resource(WindowArea::new(W as f32, H as f32));
        let mut effects = GpuEffects::new();
        effects.insert(1, Viewport::new(Arc::clone(&shared)));
        world.insert_resource(effects);
        world.spawn((
            Layout {
                width: Size::Fill,
                height: Size::Fill,
                ..Layout::column()
            },
            EffectSlot::new(1),
        ));
    }

    let mut gpu = Exporter::new().expect("headless Vulkan exporter");
    let mut render = |scene: Scene3d| -> rndr_render::RgbaImage {
        *shared.lock().unwrap() = scene;
        app.update();
        let frame = rndr_paint::frame(&mut app);
        gpu.render_frame(Some(app.world()), &frame, W, H, 1.0)
            .unwrap()
    };

    let dry_a = render(make_scene(None));
    maybe_dump_wave1_png("wave1_water_dry_fold.png", &dry_a);

    let mut water_t0 = WaterSurface::tropical_cove(0.0);
    water_t0.bounds_min = [-18.0, -18.0];
    water_t0.bounds_max = [18.0, 18.0];
    let cove_t0 = render(make_scene(Some(water_t0)));
    maybe_dump_wave1_png("wave1_water_tropical_cove.png", &cove_t0);

    let mut water_t1 = water_t0;
    water_t1.time = 1.8;
    let cove_t1 = render(make_scene(Some(water_t1)));

    let dry_b = render(make_scene(None));

    // 1. Disabling water restores exact byte-for-byte RNDR Fold pixels!
    assert_eq!(
        dry_a.rgba, dry_b.rgba,
        "disabling scene.water must restore byte-identical Fold baseline pixels"
    );

    // 2. Water must shift the left/deep basin decisively toward turquoise/blue vs dry sand.
    let (dry_px, rem0) = dry_a.rgba.as_chunks::<4>();
    let (w0_px, rem1) = cove_t0.rgba.as_chunks::<4>();
    let (w1_px, rem2) = cove_t1.rgba.as_chunks::<4>();
    assert!(rem0.is_empty() && rem1.is_empty() && rem2.is_empty());

    let mut water_changed = 0usize;
    let mut turquoise_pixels = 0usize;
    let mut anim_changed = 0usize;
    for y in (H / 5)..(H * 9 / 10) {
        for x in 8..(W - 8) {
            let idx = (y * W + x) as usize;
            let [dr, dg, db, _] = dry_px[idx];
            let [r0, g0, b0, _] = w0_px[idx];
            let [r1, g1, b1, _] = w1_px[idx];
            let delta = u32::from(dr.abs_diff(r0))
                + u32::from(dg.abs_diff(g0))
                + u32::from(db.abs_diff(b0));
            if delta > 18 {
                water_changed += 1;
            }
            if g0 > r0.saturating_add(16) && b0 > r0.saturating_add(16) {
                turquoise_pixels += 1;
            }
            let ad = u32::from(r0.abs_diff(r1))
                + u32::from(g0.abs_diff(g1))
                + u32::from(b0.abs_diff(b1));
            if ad > 6 {
                anim_changed += 1;
            }
        }
    }
    assert!(
        water_changed > 8_000,
        "tropical cove water must transform submerged basin & shoreline (water_changed={water_changed})"
    );
    assert!(
        turquoise_pixels > 4_000,
        "tropical cove water must exhibit vivid turquoise/cerulean Beer-Lambert absorption (turquoise_pixels={turquoise_pixels})"
    );
    assert!(
        anim_changed > 500,
        "advancing water.time must animate wave normals, caustics, and foam (anim_changed={anim_changed})"
    );
}

fn maybe_dump_wave2_png(name: &str, image: &rndr_render::RgbaImage) {
    if let Ok(dir) = std::env::var("RNDR_DUMP_WAVE2_PROOFS_DIR") {
        let path = std::path::Path::new(&dir);
        let _ = std::fs::create_dir_all(path);
        if let Ok(png) = rndr_render::encode_png(image) {
            let _ = std::fs::write(path.join(name), png);
        }
    }
}

#[test]
fn vegetation_biome_multi_species_canopy_shadows_wind_residency_and_restores_fold() {
    use rndr_motion::{Terrain, TerrainMaterialStack, VegetationField, VegetationResidencyStats};
    use rndr_render::{EffectContext, GpuEffect};
    use std::sync::Mutex;

    const W: u32 = 512;
    const H: u32 = 320;

    struct ObservedViewport(Arc<Mutex<Viewport>>);
    impl GpuEffect for ObservedViewport {
        fn draw(&mut self, cx: &mut EffectContext<'_>) {
            self.0.lock().unwrap().draw(cx);
        }
    }

    // Build a sunlit CRPG coastal meadow with a winding cobblestone village road and rocky ridge.
    let res = 64u32;
    let size = 36.0_f32;
    let mut heights = Vec::with_capacity((res * res) as usize);
    for gz in 0..res {
        let z = ((gz as f32) / ((res - 1) as f32) - 0.5) * size;
        for gx in 0..res {
            let x = ((gx as f32) / ((res - 1) as f32) - 0.5) * size;
            let gentle = 0.42 * (x * 0.16).sin() * (z * 0.14).cos() + 0.22 * ((x + z) * 0.22).cos();
            let ridge = if z < -8.5 {
                ((-8.5 - z) * 0.65).clamp(0.0, 4.8)
            } else {
                0.0
            };
            heights.push(gentle + ridge);
        }
    }

    let mut terrain = Terrain {
        size,
        resolution: res,
        height_scale: 5.0,
        rock_slope: 0.34,
        snow_height: 20.0,
        heights: Some(heights),
        ..Terrain::default()
    };
    let mut stack = TerrainMaterialStack::crpg_coastal_village(128);
    let road_pts = [
        [-2.4, 15.0],
        [-1.0, 6.0],
        [0.4, -1.0],
        [2.2, -9.0],
        [3.6, -15.0],
    ];
    stack
        .splat
        .paint_polyline_road(size, &road_pts, 1.85, 1.1, 2, 1);
    terrain = terrain.with_materials(stack);

    let mut veg_base = VegetationField::crpg_coastal_meadow(size, 4242);
    veg_base.chunk_size = 9.0;
    veg_base
        .mask
        .exclude_polyline_road(size, &road_pts, 2.25, 1.25);

    let make_scene = |vegetation: Option<VegetationField>| Scene3d {
        camera: OrbitCamera {
            target: Vec3::new(-0.8, 1.1, -2.6),
            yaw: -0.18,
            pitch: 0.46,
            distance: 15.8,
            ..OrbitCamera::default()
        },
        light: Light {
            toward: Vec3::new(0.62, 0.64, 0.45).normalize(),
            color: Color::rgb(1.0, 0.96, 0.88),
            intensity: 1.5,
            ambient: 0.16,
            ..Light::default()
        },
        floor: Floor::None,
        sky: Some(Sky::new(SkyKind::Day)),
        terrain: Some(terrain.clone()),
        vegetation,
        ao_strength: 0.55,
        camera_cut: true,
        ..Scene3d::default()
    };

    let shared = SharedScene::default();
    let viewport = Arc::new(Mutex::new(Viewport::new(Arc::clone(&shared))));
    assert_eq!(
        viewport.lock().unwrap().vegetation_residency_stats(),
        VegetationResidencyStats::default(),
        "before first draw, GPU vegetation residency must be zero"
    );

    let mut app = App::new();
    {
        let world = app.world_mut();
        world.insert_resource(WindowArea::new(W as f32, H as f32));
        let mut effects = GpuEffects::new();
        effects.insert(1, ObservedViewport(Arc::clone(&viewport)));
        world.insert_resource(effects);
        world.spawn((
            Layout {
                width: Size::Fill,
                height: Size::Fill,
                ..Layout::column()
            },
            EffectSlot::new(1),
        ));
    }

    let mut gpu = Exporter::new().expect("headless Vulkan exporter");
    let mut render = |scene: Scene3d| -> rndr_render::RgbaImage {
        *shared.lock().unwrap() = scene;
        app.update();
        let frame = rndr_paint::frame(&mut app);
        gpu.render_frame(Some(app.world()), &frame, W, H, 1.0)
            .unwrap()
    };

    // 1. Bare terrain baseline (RNDR Fold).
    let bare_a = render(make_scene(None));
    maybe_dump_wave2_png("wave2_vegetation_bare_terrain.png", &bare_a);

    // 2. Full multi-species coastal meadow at wind_time = 0.0.
    let veg_t0_img = render(make_scene(Some(veg_base.clone())));
    maybe_dump_wave2_png("wave2_vegetation_coastal_meadow.png", &veg_t0_img);
    let stats_full = viewport.lock().unwrap().vegetation_residency_stats();
    assert!(
        stats_full.resident_chunks > 0
            && stats_full.visible_camera_chunks > 0
            && stats_full.shadow_caster_chunks > 0
            && stats_full.resident_instances > 100,
        "multi-species coastal meadow must populate resident chunks, camera/shadow visibility, and instances: {stats_full:?}"
    );

    // 3. Advance wind time & strength — canopy silhouettes and wind-swayed shadows must visibly animate.
    let mut veg_wind = veg_base.clone();
    veg_wind.wind_time = 2.6;
    veg_wind.wind_strength = 0.52;
    let veg_t1_img = render(make_scene(Some(veg_wind)));

    // 4. Tighten residency budget to 2 chunks — RNDR Fold residency manager must evict distant chunks cleanly.
    let mut veg_capped = veg_base.clone();
    veg_capped.max_resident_chunks = 2;
    let _veg_capped_img = render(make_scene(Some(veg_capped)));
    let stats_capped = viewport.lock().unwrap().vegetation_residency_stats();
    assert!(
        stats_capped.resident_chunks <= 2 && stats_capped.evicted_chunks > 0,
        "tightening max_resident_chunks must cap residency and evict distant chunks: {stats_capped:?}"
    );

    // 5. Disabling vegetation restores exact byte-for-byte RNDR Fold pixels.
    let bare_b = render(make_scene(None));
    assert_eq!(
        bare_a.rgba, bare_b.rgba,
        "disabling scene.vegetation must restore byte-identical RNDR Fold baseline pixels"
    );

    let (bare_px, rem0) = bare_a.rgba.as_chunks::<4>();
    let (v0_px, rem1) = veg_t0_img.rgba.as_chunks::<4>();
    let (v1_px, rem2) = veg_t1_img.rgba.as_chunks::<4>();
    assert!(rem0.is_empty() && rem1.is_empty() && rem2.is_empty());

    let mut veg_changed = 0usize;
    let mut wind_changed = 0usize;
    let mut green_canopy_px = 0usize;
    for y in (H / 8)..(H * 15 / 16) {
        for x in 8..(W - 8) {
            let idx = (y * W + x) as usize;
            let [br, bg, bb, _] = bare_px[idx];
            let [r0, g0, b0, _] = v0_px[idx];
            let [r1, g1, b1, _] = v1_px[idx];
            let d = u32::from(br.abs_diff(r0))
                + u32::from(bg.abs_diff(g0))
                + u32::from(bb.abs_diff(b0));
            if d > 18 {
                veg_changed += 1;
            }
            if g0 > r0.saturating_add(10) && g0 > b0.saturating_add(12) {
                green_canopy_px += 1;
            }
            let wd = u32::from(r0.abs_diff(r1))
                + u32::from(g0.abs_diff(g1))
                + u32::from(b0.abs_diff(b1));
            if wd > 8 {
                wind_changed += 1;
            }
        }
    }
    assert!(
        veg_changed > 12_000 && green_canopy_px > 8_000,
        "multi-species vegetation must substantially populate the coastal meadow (veg_changed={veg_changed}, green_canopy_px={green_canopy_px})"
    );
    assert!(
        wind_changed > 1_000,
        "advancing vegetation wind_time must visibly animate foliage & canopy shadows (wind_changed={wind_changed})"
    );
}

#[test]
fn lightmap_baked_contact_ao_color_bounce_and_character_probes_restore_fold() {
    use rndr_motion::{
        bake_scene_lightmap_with_canopies, extract_character_probes, LightProbe, LightmapConfig,
        SceneLightmap, SculptMesh, MAX_LOCAL_PROBES,
    };

    const W: u32 = 512;
    const H: u32 = 320;

    // Build a sunlit Mediterranean courtyard with:
    // - Left: tall sunlit terracotta-orange stucco wall (emits warm 1-bounce color bleed onto floor)
    // - Right: deep stone colonnade / porch overhang (produces strong baked contact AO in shaded alcove)
    // - Center-front: a dynamic skinned character statue lit by auto-extracted L1 SH LightProbes
    let char_glb = SculptMesh::subdivided_cube(0.85, 2).to_glb(
        "CourtyardHero",
        Color::rgb(0.88, 0.86, 0.82),
        Look {
            roughness: Some(0.55),
            ..Look::default()
        },
    );
    let char_model = Arc::new(Model::read(char_glb).expect("hero GLB parses"));
    let mut char_project = Project::default();
    char_project
        .add_model(char_model, "Hero", Vec3::new(0.2, 0.9, 1.4))
        .expect("add hero model");
    let hero_template = char_project.document().scene(0.0, OrbitCamera::default());

    let build_base_scene = |lightmap: Option<SceneLightmap>, probes: Vec<LightProbe>| {
        let mut scene = Scene3d {
            camera: OrbitCamera {
                target: Vec3::new(0.1, 1.1, 0.0),
                yaw: 0.14,
                pitch: 0.40,
                distance: 11.2,
                ..OrbitCamera::default()
            },
            light: Light {
                // Low warm afternoon sun coming from +X/+Z hitting the left terracotta wall directly.
                toward: Vec3::new(0.72, 0.56, 0.41).normalize(),
                color: Color::rgb(1.0, 0.95, 0.86),
                intensity: 1.55,
                ambient: 0.28,
                ..Light::default()
            },
            floor: Floor::None,
            sky: Some(Sky::new(SkyKind::Day)),
            ao_strength: 0.35,
            lightmap,
            probes,
            camera_cut: true,
            ..Scene3d::default()
        };

        // Keep hero bones & skin first so indices stay stable.
        scene.cubes.extend(hero_template.cubes.clone());
        scene.skins.extend(hero_template.skins.clone());

        // Neutral light limestone courtyard floor slab (y = 0 top surface).
        scene.cubes.push(Cube {
            position: Vec3::new(0.0, -0.25, 0.0),
            scale: Vec3::new(16.0, 0.5, 16.0),
            color: Color::rgb(0.76, 0.75, 0.73),
            look: Look {
                roughness: Some(0.82),
                ..Look::default()
            },
            ..Cube::default()
        });

        // Left sunlit terracotta stucco wall (bright orange-red facing +X toward the sun!).
        scene.cubes.push(Cube {
            position: Vec3::new(-3.2, 2.2, -0.5),
            scale: Vec3::new(0.55, 4.4, 7.6),
            color: Color::rgb(0.92, 0.26, 0.10),
            look: Look {
                roughness: Some(0.78),
                ..Look::default()
            },
            ..Cube::default()
        });

        // Back warm sandstone garden wall connecting terracotta wall & colonnade.
        scene.cubes.push(Cube {
            position: Vec3::new(0.3, 1.8, -4.2),
            scale: Vec3::new(7.8, 3.6, 0.55),
            color: Color::rgb(0.72, 0.65, 0.54),
            look: Look {
                roughness: Some(0.85),
                ..Look::default()
            },
            ..Cube::default()
        });

        // Right deep stone porch / colonnade overhang (roof slab + 3 stone pillars + back wall)
        // to produce unmistakable baked contact AO underneath!
        scene.cubes.push(Cube {
            position: Vec3::new(2.9, 2.55, -1.2),
            scale: Vec3::new(4.2, 0.45, 5.8),
            color: Color::rgb(0.58, 0.56, 0.52),
            look: Look {
                roughness: Some(0.88),
                ..Look::default()
            },
            ..Cube::default()
        });
        scene.cubes.push(Cube {
            position: Vec3::new(4.8, 1.25, -1.2),
            scale: Vec3::new(0.45, 2.5, 5.8),
            color: Color::rgb(0.60, 0.57, 0.53),
            look: Look {
                roughness: Some(0.88),
                ..Look::default()
            },
            ..Cube::default()
        });
        for &pz in &[-3.6_f32, -1.2, 1.2] {
            scene.cubes.push(Cube {
                position: Vec3::new(1.1, 1.25, pz),
                scale: Vec3::new(0.42, 2.5, 0.42),
                color: Color::rgb(0.66, 0.62, 0.56),
                look: Look {
                    roughness: Some(0.85),
                    ..Look::default()
                },
                ..Cube::default()
            });
        }
        scene
    };

    let base_scene = build_base_scene(None, Vec::new());
    let canopies = [(Vec3::new(-1.8, 3.3, 2.6), 1.65, [0.18, 0.42, 0.14])];
    let lm_cfg = LightmapConfig {
        resolution: 64,
        samples_per_texel: 40,
        ao_radius: 5.5,
        ao_strength: 0.92,
        bounce_strength: 1.0,
        sun_bounce_intensity: 2.1,
        denoise_passes: 2,
        ..LightmapConfig::default()
    };
    let (lightmap, bake_stats) = bake_scene_lightmap_with_canopies(&base_scene, &canopies, &lm_cfg);
    assert!(
        bake_stats.texels_baked == 64 * 64
            && bake_stats.occluder_boxes >= 6
            && bake_stats.occluder_canopies == 1
            && bake_stats.min_ao < 0.45,
        "baked courtyard lightmap must capture real static boxes, canopy, and deep contact AO: {bake_stats:?}"
    );
    let char_probes = extract_character_probes(&base_scene, &lightmap, [4, 4], 1.1);
    assert!(
        !char_probes.is_empty() && char_probes.len() <= MAX_LOCAL_PROBES,
        "extract_character_probes must emit valid bounded probes for dynamic skins: {}",
        char_probes.len()
    );

    let shared = SharedScene::default();
    let mut app = App::new();
    {
        let world = app.world_mut();
        world.insert_resource(WindowArea::new(W as f32, H as f32));
        let mut effects = GpuEffects::new();
        effects.insert(1, Viewport::new(Arc::clone(&shared)));
        world.insert_resource(effects);
        world.spawn((
            Layout {
                width: Size::Fill,
                height: Size::Fill,
                ..Layout::column()
            },
            EffectSlot::new(1),
        ));
    }

    let mut gpu = Exporter::new().expect("headless Vulkan exporter");
    let mut render = |scene: Scene3d| -> rndr_render::RgbaImage {
        *shared.lock().unwrap() = scene;
        app.update();
        let frame = rndr_paint::frame(&mut app);
        gpu.render_frame(Some(app.world()), &frame, W, H, 1.0)
            .unwrap()
    };

    let unbaked_a = render(build_base_scene(None, Vec::new()));
    maybe_dump_wave2_png("wave2_lightmap_unbaked_fold.png", &unbaked_a);

    let baked_img = render(build_base_scene(Some(lightmap), char_probes));
    maybe_dump_wave2_png("wave2_lightmap_baked_bounce_ao.png", &baked_img);

    let unbaked_b = render(build_base_scene(None, Vec::new()));

    // 1. Disabling lightmap & probes restores exact byte-for-byte RNDR Fold pixels.
    assert_eq!(
        unbaked_a.rgba, unbaked_b.rgba,
        "disabling scene.lightmap and probes must restore byte-identical RNDR Fold pixels"
    );

    let (unb_px, rem0) = unbaked_a.rgba.as_chunks::<4>();
    let (bak_px, rem1) = baked_img.rgba.as_chunks::<4>();
    assert!(rem0.is_empty() && rem1.is_empty());

    let mut changed = 0usize;
    let mut darkened_under_porch = 0usize;
    let mut warmth_shift_sum = 0_i64;
    let mut warmth_samples = 0_i64;
    for y in (H / 3)..(H * 9 / 10) {
        for x in 12..(W - 12) {
            let idx = (y * W + x) as usize;
            let [ur, ug, ub, _] = unb_px[idx];
            let [br, bg, bb, _] = bak_px[idx];
            let d = u32::from(ur.abs_diff(br))
                + u32::from(ug.abs_diff(bg))
                + u32::from(ub.abs_diff(bb));
            if d > 8 {
                changed += 1;
            }
            // Right half (porch colonnade floor): baked contact AO darkens the occluded alcove.
            if x > W / 2 && y > H / 2 {
                let u_lum = u32::from(ur) + u32::from(ug) + u32::from(ub);
                let b_lum = u32::from(br) + u32::from(bg) + u32::from(bb);
                if b_lum + 10 < u_lum {
                    darkened_under_porch += 1;
                }
            }
            // Left-center floor beside sunlit terracotta wall: baked 1-bounce warms (R - B).
            if x > W / 5 && x < W / 2 && y > H * 3 / 5 {
                let u_warm = i64::from(ur) - i64::from(ub);
                let b_warm = i64::from(br) - i64::from(bb);
                warmth_shift_sum += b_warm - u_warm;
                warmth_samples += 1;
            }
        }
    }
    let mean_warmth_shift = warmth_shift_sum as f64 / warmth_samples.max(1) as f64;
    assert!(
        changed > 4_000,
        "baked scene lightmap must visibly transform static courtyard lighting (changed={changed})"
    );
    assert!(
        darkened_under_porch > 800,
        "baked contact AO must decisively darken the stone porch alcove (darkened_under_porch={darkened_under_porch})"
    );
    assert!(
        mean_warmth_shift > 2.0,
        "1-bounce terracotta wall color bleeding must measurably warm the adjacent floor (mean_warmth_shift={mean_warmth_shift:.2})"
    );
}

fn maybe_dump_wave3_png(name: &str, image: &rndr_render::RgbaImage) {
    if let Ok(dir) = std::env::var("RNDR_DUMP_WAVE3_PROOFS_DIR") {
        let path = std::path::Path::new(&dir);
        let _ = std::fs::create_dir_all(path);
        if let Ok(png) = rndr_render::encode_png(image) {
            let _ = std::fs::write(path.join(name), png);
        }
    }
}

#[test]
fn decals_env_dirt_moss_wear_and_tactical_ground_rings_ortho_and_restore_fold() {
    use rndr_motion::{Terrain, TerrainMaterialStack, WorldDecal};

    const W: u32 = 512;
    const H: u32 = 320;

    // Sculpt a sunlit CRPG village plaza sloping softly up toward a mossy ridge.
    let res = 48u32;
    let size = 28.0_f32;
    let mut heights = Vec::with_capacity((res * res) as usize);
    for gz in 0..res {
        let z = ((gz as f32) / ((res - 1) as f32) - 0.5) * size;
        for gx in 0..res {
            let x = ((gx as f32) / ((res - 1) as f32) - 0.5) * size;
            let slope = 0.25 * (x * 0.18).sin() * (z * 0.16).cos()
                + (if z < -3.0 { (-3.0 - z) * 0.22 } else { 0.0 });
            heights.push(slope);
        }
    }

    let mut terrain = Terrain {
        size,
        resolution: res,
        height_scale: 4.0,
        rock_slope: 0.36,
        snow_height: 20.0,
        heights: Some(heights),
        ..Terrain::default()
    };
    let mut stack = TerrainMaterialStack::crpg_coastal_village(128);
    let road_pts = [[-4.0, 10.0], [-1.5, 3.0], [1.0, -3.0], [3.5, -10.0]];
    stack
        .splat
        .paint_polyline_road(size, &road_pts, 2.6, 1.3, 2, 1);
    terrain = terrain.with_materials(stack);

    let y_at = |x: f32, z: f32| terrain.height_at(x, z);

    // Environmental dirt, moss, wear, cracked stone, and rainwater puddle decals + CRPG tactical rings!
    let decals = vec![
        WorldDecal::dirt(
            Vec3::new(-1.8, y_at(-1.8, 1.2), 1.2),
            Vec3::new(2.3, 1.5, 2.3),
        ),
        WorldDecal::moss(
            Vec3::new(3.2, y_at(3.2, -2.0), -2.0),
            Vec3::new(2.4, 1.5, 2.4),
        ),
        WorldDecal::cracked_stone(
            Vec3::new(0.2, y_at(0.2, 0.2), 0.2),
            Vec3::new(2.0, 1.5, 2.0),
        ),
        WorldDecal::puddle(
            Vec3::new(-2.8, y_at(-2.8, -2.6), -2.6),
            Vec3::new(1.8, 1.5, 1.8),
        ),
        WorldDecal::area_indicator(
            Vec3::new(2.2, y_at(2.2, 1.4), 1.4),
            2.6,
            Color::rgb(0.95, 0.72, 0.18),
        ),
        WorldDecal::selection_ring(
            Vec3::new(-0.8, y_at(-0.8, 0.4), 0.4),
            1.15,
            Color::rgb(0.14, 0.92, 0.56),
        ),
        WorldDecal::selection_ring(
            Vec3::new(1.4, y_at(1.4, -1.2), -1.2),
            1.05,
            Color::rgb(0.28, 0.72, 1.0),
        ),
        WorldDecal::selection_ring(
            Vec3::new(-3.2, y_at(-3.2, -1.0), -1.0),
            1.1,
            Color::rgb(0.96, 0.24, 0.20),
        ),
        WorldDecal::move_marker(
            Vec3::new(2.2, y_at(2.2, 1.4), 1.4),
            0.95,
            Color::rgb(1.0, 0.86, 0.28),
        ),
    ];

    let make_scene = |camera: OrbitCamera, scene_decals: Vec<WorldDecal>| Scene3d {
        camera,
        light: Light {
            toward: Vec3::new(0.58, 0.68, 0.45).normalize(),
            color: Color::rgb(1.0, 0.96, 0.88),
            intensity: 1.45,
            ambient: 0.18,
            ..Light::default()
        },
        floor: Floor::None,
        sky: Some(Sky::new(SkyKind::Day)),
        terrain: Some(terrain.clone()),
        decals: scene_decals,
        ao_strength: 0.45,
        camera_cut: true,
        ..Scene3d::default()
    };

    let long_lens_cam = OrbitCamera {
        target: Vec3::new(-0.2, y_at(-0.2, 0.0), 0.0),
        yaw: 0.35,
        pitch: 0.78,
        distance: 22.0,
        fov_y: 26.0_f32.to_radians(),
        ..OrbitCamera::default()
    };
    let ortho_cam = OrbitCamera {
        target: Vec3::new(-0.2, y_at(-0.2, 0.0), 0.0),
        yaw: 0.35,
        pitch: 0.78,
        distance: 22.0,
        ortho_height: Some(11.5),
        ..OrbitCamera::default()
    };

    let shared = SharedScene::default();
    let mut app = App::new();
    {
        let world = app.world_mut();
        world.insert_resource(WindowArea::new(W as f32, H as f32));
        let mut effects = GpuEffects::new();
        effects.insert(1, Viewport::new(Arc::clone(&shared)));
        world.insert_resource(effects);
        world.spawn((
            Layout {
                width: Size::Fill,
                height: Size::Fill,
                ..Layout::column()
            },
            EffectSlot::new(1),
        ));
    }

    let mut gpu = Exporter::new().expect("headless Vulkan exporter");
    let mut render = |scene: Scene3d| -> rndr_render::RgbaImage {
        *shared.lock().unwrap() = scene;
        app.update();
        let frame = rndr_paint::frame(&mut app);
        gpu.render_frame(Some(app.world()), &frame, W, H, 1.0)
            .unwrap()
    };

    let clean_a = render(make_scene(long_lens_cam, Vec::new()));
    maybe_dump_wave3_png("wave3_decals_clean_fold.png", &clean_a);

    let long_lens_img = render(make_scene(long_lens_cam, decals.clone()));
    maybe_dump_wave3_png("wave3_decals_long_lens.png", &long_lens_img);

    let ortho_img = render(make_scene(ortho_cam, decals));
    maybe_dump_wave3_png("wave3_decals_ortho_tactical.png", &ortho_img);

    let clean_b = render(make_scene(long_lens_cam, Vec::new()));

    // 1. Disabling decals restores exact byte-for-byte RNDR Fold pixels!
    assert_eq!(
        clean_a.rgba, clean_b.rgba,
        "clearing scene.decals must restore byte-identical RNDR Fold pixels"
    );

    // 2. Decals + ground rings must visibly project onto the cobblestone plaza & sloped terrain.
    let (clean_px, r0) = clean_a.rgba.as_chunks::<4>();
    let (ll_px, r1) = long_lens_img.rgba.as_chunks::<4>();
    let (or_px, r2) = ortho_img.rgba.as_chunks::<4>();
    assert!(r0.is_empty() && r1.is_empty() && r2.is_empty());

    let mut decal_changed = 0usize;
    let mut bright_ring_px = 0usize;
    let mut ortho_ring_px = 0usize;
    for idx in 0..clean_px.len() {
        let [cr, cg, cb, _] = clean_px[idx];
        let [lr, lg, lb, _] = ll_px[idx];
        let [or_, og, ob, _] = or_px[idx];
        let d =
            u32::from(cr.abs_diff(lr)) + u32::from(cg.abs_diff(lg)) + u32::from(cb.abs_diff(lb));
        if d > 16 {
            decal_changed += 1;
        }
        // Emerald, cyan, crimson, or gold high-visibility tactical rings.
        let is_ring = |r: u8, g: u8, b: u8| {
            (g > 170 && g > r.saturating_add(40))
                || (r > 180 && g > 140 && b < 110)
                || (r > 180 && g < 90 && b < 90)
                || (b > 180 && g > 140 && r < 110)
        };
        if is_ring(lr, lg, lb) {
            bright_ring_px += 1;
        }
        if is_ring(or_, og, ob) {
            ortho_ring_px += 1;
        }
    }
    assert!(
        decal_changed > 6_000,
        "env decals & tactical ground rings must visibly project onto terrain (decal_changed={decal_changed})"
    );
    assert!(
        bright_ring_px > 500 && ortho_ring_px > 500,
        "tactical ground rings must render crisply in both LongLens ({bright_ring_px}) and Orthographic ({ortho_ring_px}) views"
    );
    assert_ne!(
        long_lens_img.rgba, ortho_img.rgba,
        "orthographic and long-lens projections must produce distinct framing"
    );
}
