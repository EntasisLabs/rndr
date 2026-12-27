//! What a viewport puts on screen, read back from a headless export.

use std::sync::Arc;

use rndr_core::{App, Color, EffectSlot, Layout, Rect, Size, Viewport as WindowArea};
use rndr_motion::glam::{self, EulerRot, Quat, Vec3};
use rndr_motion::{
    Cube, Edit, Face, FaceCanvas, Floor, Hit, Light, Model, OrbitCamera, Project, Scene3d, Shape,
    SharedScene, TrackEdit, Viewport,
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
    for shape in Shape::ALL {
        let mut seen = [0; 3];
        for yaw in [0.3, 2.4, 4.0] {
            let mut cube = squashed(shape);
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
                    let edge = (u - 0.5).abs().min(u).min(1.0 - u);
                    let shown = channel(&image, x, y);
                    let want = match (u < 0.5, v < 0.75) {
                        (_, false) => 2,
                        (true, true) => 0,
                        (false, true) => 1,
                    };
                    let clear = want == 2 || (edge > 0.08 && v > 0.1);
                    if (v - 0.75).abs() > 0.06 && clear {
                        seen[want] += 1;
                        assert_eq!(shown, Some(want), "{shape:?} {hit:?}");
                    }
                }
            }
        }
        assert!(seen.iter().all(|n| *n > 300), "{shape:?} {seen:?}");
    }
}

/// The way a point on a shape faces, toward the viewer if it has two sides.
fn normal(cube: &Cube, hit: Hit, at: Vec3, eye: Vec3) -> Vec3 {
    let own = cube.model().inverse().transform_point3(at);
    let facing = match (cube.shape, hit.face) {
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
                        scene.cubes = vec![squashed(shape)];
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
                        shape,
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
