//! Makes a few people, and writes a picture and a `.glb` file of each:
//!
//! ```text
//! cargo run --release -p rndr_character --example lineup -- folder
//! ```
//!
//! With `moves` after that, it is what everyone can do.

use std::path::Path;
use std::sync::Arc;

use rndr_character::{Beard, Build, Cut, Finish, Garment, Hair, Person};
use rndr_core::{App, EffectSlot, Layout, Size, Viewport as WindowArea};
use rndr_motion::glam::Vec3;
use rndr_motion::{Edit, OrbitCamera, Project, SharedScene, Sky, SkyKind, Viewport};
use rndr_render::{Exporter, GpuEffects};

fn wears(all: &[(Cut, Finish)]) -> Vec<Garment> {
    let all = all.iter();
    all.map(|(cut, finish)| Garment::new(*cut, *finish))
        .collect()
}

fn people() -> Vec<(&'static str, Person)> {
    let black = Finish::cloth(0.09, 0.09, 0.11);
    let white = Finish::cloth(0.92, 0.92, 0.9);
    let denim = Finish::cloth(0.17, 0.23, 0.36);
    let mut boxer = Person {
        build: Build {
            man: 1.0,
            tall: 1.84,
            muscle: 0.85,
            looks: [0.0, 0.2, 1.0],
            ..Build::default()
        },
        hair: Some(Hair::Swept),
        beard: Some(Beard::Short),
        clothes: wears(&[
            (Cut::Tee, white),
            (Cut::Jacket, Finish::leather(0.45, 0.07, 0.07)),
            (Cut::Trousers, denim),
            (Cut::Boots, Finish::leather(0.10, 0.08, 0.07)),
            (Cut::Belt, Finish::leather(0.13, 0.08, 0.05)),
        ]),
        ..Person::default()
    };
    boxer.build.set("Jaw width", 0.5);
    let runner = Person {
        build: Build {
            man: 0.0,
            tall: 1.68,
            muscle: 0.6,
            weight: 0.42,
            looks: [0.0, 1.0, 0.1],
            ..Build::default()
        },
        skin: Finish::new(0.88, 0.69, 0.55, 0.0, 0.5),
        hair: Some(Hair::Ponytail),
        hair_color: Finish::new(0.05, 0.04, 0.05, 0.0, 0.4),
        clothes: wears(&[
            (Cut::Tank, Finish::cloth(0.95, 0.35, 0.55)),
            (Cut::Leggings, black),
            (Cut::Shoes, Finish::cloth(0.25, 0.75, 0.80)),
            (Cut::Gloves, Finish::leather(0.12, 0.12, 0.13)),
        ]),
        ..Person::default()
    };
    let boss = Person {
        build: Build {
            man: 1.0,
            tall: 1.9,
            age: 55.0,
            weight: 0.8,
            looks: [0.0, 0.0, 1.0],
            ..Build::default()
        },
        hair: Some(Hair::Short),
        beard: Some(Beard::Full),
        hair_color: Finish::new(0.55, 0.54, 0.52, 0.0, 0.6),
        clothes: wears(&[
            (Cut::Shirt, white),
            (Cut::Tie, Finish::cloth(0.5, 0.05, 0.08)),
            (Cut::Blazer, black),
            (Cut::Trousers, black),
            (Cut::Shoes, Finish::leather(0.06, 0.05, 0.05)),
            (Cut::Glasses, Finish::leather(0.05, 0.05, 0.05)),
        ]),
        ..Person::default()
    };
    let singer = Person {
        build: Build {
            man: 0.05,
            tall: 1.74,
            looks: [1.0, 0.0, 0.1],
            ..Build::default()
        },
        skin: Finish::new(0.38, 0.24, 0.17, 0.0, 0.5),
        hair: Some(Hair::Long),
        clothes: wears(&[
            (Cut::Tee, Finish::cloth(0.98, 0.78, 0.2)),
            (Cut::Skirt, Finish::cloth(0.35, 0.2, 0.5)),
            (Cut::Boots, Finish::leather(0.08, 0.07, 0.08)),
        ]),
        ..Person::default()
    };
    let rebel = Person {
        build: Build {
            man: 0.9,
            tall: 1.76,
            weight: 0.3,
            ..Build::default()
        },
        hair: Some(Hair::Spiky),
        hair_color: Finish::new(0.2, 0.75, 0.9, 0.0, 0.45),
        clothes: wears(&[
            (Cut::Tank, black),
            (Cut::Trousers, Finish::cloth(0.33, 0.35, 0.28)),
            (Cut::Shoes, Finish::cloth(0.85, 0.2, 0.15)),
        ]),
        ..Person::default()
    };
    let baker = Person {
        build: Build {
            man: 0.0,
            weight: 0.9,
            tall: 1.6,
            age: 60.0,
            ..Build::default()
        },
        hair: Some(Hair::Bun),
        hair_color: Finish::new(0.7, 0.68, 0.66, 0.0, 0.6),
        clothes: wears(&[
            (Cut::Shirt, Finish::cloth(0.5, 0.65, 0.8)),
            (Cut::Trousers, Finish::cloth(0.3, 0.25, 0.22)),
            (Cut::Shoes, Finish::leather(0.3, 0.2, 0.12)),
        ]),
        ..Person::default()
    };
    vec![
        ("boxer", boxer),
        ("runner", runner),
        ("boss", boss),
        ("singer", singer),
        ("rebel", rebel),
        ("baker", baker),
    ]
}

/// A window that shows one scene, without a screen.
struct Stage {
    app: App,
    scene: SharedScene,
    exporter: Exporter,
    size: [u32; 2],
}

impl Stage {
    fn new(size: [u32; 2]) -> Self {
        let scene = SharedScene::default();
        let mut app = App::new();
        let world = app.world_mut();
        world.insert_resource(WindowArea::new(size[0] as f32, size[1] as f32));
        let mut effects = GpuEffects::new();
        effects.insert(1, Viewport::new(Arc::clone(&scene)));
        world.insert_resource(effects);
        let layout = Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        };
        world.spawn((layout, EffectSlot::new(1)));
        let exporter = Exporter::new().expect("a graphics adapter");
        Self {
            app,
            scene,
            exporter,
            size,
        }
    }

    fn picture(&mut self, project: &Project, frame: f32, camera: OrbitCamera, to: &Path) {
        let mut scene = project.document().scene(frame, camera);
        scene.sky = Some(Sky::new(SkyKind::Day));
        *self.scene.lock().expect("nobody else has it") = scene;
        self.app.update();
        let frame = rndr_paint::frame(&mut self.app);
        let world = Some(self.app.world());
        let [width, height] = self.size;
        let image = self
            .exporter
            .render_frame(world, &frame, width, height, 1.0);
        let png = rndr_render::encode_png(&image.expect("a picture")).expect("a PNG");
        std::fs::write(to, png).expect("room for it");
    }
}

fn main() {
    let folder = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    let folder = Path::new(&folder);
    let shows_moves = std::env::args().nth(2).is_some_and(|what| what == "moves");
    let mut everyone = Project::default();
    let mut stage = Stage::new([1500, 900]);
    for (at, (name, person)) in people().into_iter().enumerate() {
        let file = person.to_glb().expect("a file");
        std::fs::write(folder.join(format!("{name}.glb")), &file).expect("room for it");
        let model = Arc::new(rndr_motion::Model::read(file).expect("it was just made"));
        let place = Vec3::X * (2.75 - at as f32 * 1.1);
        everyone
            .add_model(Arc::clone(&model), name, place)
            .expect("room for one more");
        let mut alone = Project::default();
        alone
            .add_model(Arc::clone(&model), name, Vec3::ZERO)
            .expect("room for one");
        if shows_moves {
            // What everyone can do, from the side.
            let clips: Vec<(String, f32)> = {
                let clips = model.clips().iter();
                clips.map(|c| (c.name().to_owned(), c.seconds())).collect()
            };
            for (clip, (move_name, seconds)) in clips.into_iter().enumerate() {
                let mut project = Project::default();
                let id = project.add_model(Arc::clone(&model), "Someone", Vec3::ZERO);
                let perform = Edit::Perform {
                    id: id.expect("room for one"),
                    clip,
                    frame: 0,
                    repeat: false,
                };
                project.edit(perform).expect("it is theirs");
                let last = seconds * project.document().fps() as f32;
                for (part, share) in [0.0, 0.25, 0.45, 0.7].into_iter().enumerate() {
                    let camera = OrbitCamera {
                        target: Vec3::Y * 0.95,
                        yaw: 1.0,
                        pitch: 0.08,
                        distance: 4.2,
                        ..OrbitCamera::default()
                    };
                    let to = folder.join(format!("move-{move_name}-{part}.png"));
                    stage.picture(&project, last * share, camera, &to);
                }
            }
            return;
        }
        let camera = |yaw: f32, y, distance| OrbitCamera {
            target: Vec3::Y * y,
            yaw,
            pitch: 0.08,
            distance,
            ..OrbitCamera::default()
        };
        let tall = person.build.tall;
        let mut view = |what: &str, camera| {
            stage.picture(
                &alone,
                0.0,
                camera,
                &folder.join(format!("{name}-{what}.png")),
            );
        };
        view("face", camera(0.35, tall * 0.93, 0.95));
        view("back", camera(2.6, tall * 0.5, tall * 2.3));
        view("front", camera(0.3, tall * 0.5, tall * 2.3));
    }
    let camera = OrbitCamera {
        target: Vec3::Y * 0.9,
        yaw: 0.0,
        pitch: 0.08,
        distance: 6.6,
        ..OrbitCamera::default()
    };
    stage.picture(&everyone, 0.0, camera, &folder.join("everyone.png"));
}
