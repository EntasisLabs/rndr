//! Someone real on a boardwalk in a city by the water, as through the lens of a camera:
//!
//! ```text
//! cargo run --release -p rndr_character --example portrait -- picture.png [simple] [hair] [yaw] [distance] [up] [size]
//! ```
//!
//! Beside the picture it writes `picture.json`, the scene to open in the studio.

use std::sync::Arc;

use rndr_character::{Build, Complexion, Cut, Finish, Garment, Hair, Person, Style};
use rndr_core::{App, Color, EffectSlot, Layout, Size, Viewport as WindowArea};
use rndr_motion::glam::Vec3;
use rndr_motion::{
    Edit, LocalLight, Look, Model, Object, OrbitCamera, PostProcess, Project, Shape, SharedScene,
    Sky, SkyKind, Track, Viewport,
};
use rndr_render::{Exporter, GpuEffects};

fn paint(r: f32, g: f32, b: f32) -> Color {
    Color::rgb(r, g, b) // design-lint: A thing in the scene has it.
}

fn nix() -> Person {
    Person {
        style: Style::Real,
        build: Build {
            man: 0.0,
            tall: 1.70,
            age: 24.0,
            muscle: 0.55,
            weight: 0.42,
            ideal: 0.9,
            looks: [0.0, 0.5, 0.8],
            details: [
                ("Eye size", 0.6),
                ("Eye open", -0.25),
                ("Jaw width", -0.5),
                ("Heart", 0.35),
                ("Nose width", -0.45),
                ("Nose size", -0.35),
                ("Nose tip", 0.25),
                ("Upper lip", 0.35),
                ("Mouth width", -0.2),
                ("Mouth corners", 0.6),
                ("Chin height", -0.25),
            ]
            .into_iter()
            .map(|(name, much)| (name.to_owned(), much))
            .collect(),
        },
        skin: Finish::new(0.94, 0.78, 0.70, 0.0, 0.5),
        eyes: paint(0.25, 0.50, 0.72),
        hair: Some(Hair::Bun),
        hair_color: Finish::new(0.93, 0.62, 0.72, 0.0, 0.42),
        fringe: 0.8,
        locks: 0.8,
        complexion: Complexion {
            liner: 0.5,
            blush: 0.4,
            lipstick: 0.2,
            ..Complexion::default()
        },
        clothes: vec![
            Garment::new(Cut::Turtleneck, Finish::cloth(0.10, 0.12, 0.20)),
            Garment::new(Cut::Trousers, Finish::cloth(0.14, 0.15, 0.19)),
            Garment::new(Cut::Boots, Finish::leather(0.10, 0.09, 0.09)),
            Garment::new(Cut::Hoodie, Finish::cloth(0.86, 0.86, 0.88)),
            Garment::new(Cut::Headphones, Finish::new(0.90, 0.90, 0.92, 0.0, 0.35)),
            Garment::new(Cut::Headband, Finish::new(0.93, 0.93, 0.95, 0.0, 0.4)),
        ],
        ..Person::default()
    }
}

/// Someone else, in a suit for space.
fn astronaut() -> Person {
    let white = Finish::cloth(0.85, 0.86, 0.88);
    let mut suit =
        [Cut::Hoodie, Cut::Trousers, Cut::Gloves, Cut::Boots].map(|cut| Garment::new(cut, white));
    for garment in &mut suit {
        garment.loose = 0.9;
    }
    Person {
        clothes: suit.into(),
        ..Person::default()
    }
}

/// How high the boards are over the ground, which is under water.
const UP: Vec3 = Vec3::new(0.0, 0.8, 0.0);

/// What is around them, a thing at a time.
struct Stage {
    project: Project,
}

impl Stage {
    fn add(&mut self, name: &str, shape: Shape, at: Vec3, size: Vec3, color: Color, look: Look) {
        let mut object = Object::new(shape, name, color);
        object.position = Track::new(at + UP);
        object.scale = Track::new(size);
        object.look = Some(look);
        self.project.add(object).expect("room for it");
    }

    fn city(&mut self) {
        let brass = Look {
            metallic: 1.0,
            roughness: Some(0.22),
            ..Look::default()
        };
        let gold = paint(0.86, 0.62, 0.30);
        let dull = Look {
            roughness: Some(0.75),
            ..Look::default()
        };
        // Boards.
        for n in 0..56 {
            let tone = 0.85 + 0.3 * ((n * 37 % 11) as f32 / 11.0);
            let wood = paint(0.42 * tone, 0.27 * tone, 0.17 * tone);
            let at = Vec3::new(0.35, -0.04, 1.6 - n as f32 * 0.21);
            self.add(
                "Board",
                Shape::Cube,
                at,
                Vec3::new(3.3, 0.06, 0.196),
                wood,
                dull,
            );
        }
        // Railings with glass in them.
        for x in [-1.25, 1.95] {
            for n in 0..9 {
                let z = 1.2 - n as f32 * 1.35;
                self.add(
                    "Post",
                    Shape::Cylinder,
                    Vec3::new(x, 0.52, z),
                    Vec3::new(0.055, 1.06, 0.055),
                    gold,
                    brass,
                );
                self.add(
                    "Knob",
                    Shape::Sphere,
                    Vec3::new(x, 1.09, z),
                    Vec3::splat(0.085),
                    gold,
                    Look {
                        roughness: Some(0.45),
                        ..brass
                    },
                );
                let glass = Look {
                    opacity: 0.22,
                    shine: 1.0,
                    roughness: Some(0.05),
                    ..Look::default()
                };
                let size = Vec3::new(0.015, 0.78, 1.2);
                self.add(
                    "Glass",
                    Shape::Cube,
                    Vec3::new(x, 0.52, z - 0.675),
                    size,
                    paint(0.70, 0.88, 0.92),
                    glass,
                );
            }
            for y in [0.10, 1.0] {
                self.add(
                    "Rail",
                    Shape::Cube,
                    Vec3::new(x, y, -4.8),
                    Vec3::new(0.05, 0.035, 12.0),
                    gold,
                    brass,
                );
            }
        }
        // Water on both sides.
        let water = Look {
            shine: 1.0,
            roughness: Some(0.08),
            ..Look::default()
        };
        self.add(
            "Water",
            Shape::Plane,
            Vec3::new(0.0, -0.72, -28.0),
            Vec3::new(70.0, 1.0, 74.0),
            paint(0.06, 0.17, 0.21),
            water,
        );
        // Houses, with light in some of their windows.
        for n in 0..22 {
            let side = if n % 2 == 0 { -1.0 } else { 1.0 };
            let far = (n / 2) as f32;
            let odd = |by: i32| (n * by % 13) as f32 / 13.0;
            let high = 5.0 + 9.0 * odd(5) + far * 0.6;
            let at = Vec3::new(
                side * (6.0 + 2.2 * odd(7) + far * 0.25),
                high * 0.5 - 0.8,
                -4.0 - far * 3.4,
            );
            let tone = 0.35 + 0.35 * odd(3);
            let wall = paint(tone * 0.95, tone * 0.88, tone * 0.86);
            self.add(
                "House",
                Shape::Cube,
                at,
                Vec3::new(3.6, high, 3.0),
                wall,
                dull,
            );
            for w in 0..14 {
                if (w * 7 + n * 5) % 9 > 4 {
                    continue;
                }
                let y = 0.6 + (w / 2) as f32 * 1.3;
                let z = at.z + if w % 2 == 0 { -0.7 } else { 0.7 };
                let lit = [
                    paint(1.0, 0.72, 0.38),
                    paint(1.0, 0.86, 0.62),
                    paint(0.45, 0.80, 1.0),
                ];
                let glow = Look {
                    glow: 0.8,
                    ..Look::default()
                };
                if y < high - 1.2 {
                    let on = Vec3::new(at.x - side * 1.81, y, z);
                    self.add(
                        "Window",
                        Shape::Cube,
                        on,
                        Vec3::new(0.06, 0.75, 0.5),
                        lit[(w % 3) as usize],
                        glow,
                    );
                }
            }
        }
        // The end of the canal, with signs.
        self.add(
            "Tower",
            Shape::Cube,
            Vec3::new(1.0, 5.5, -42.0),
            Vec3::new(9.0, 14.0, 4.0),
            paint(0.42, 0.40, 0.46),
            dull,
        );
        let signs = [
            (
                Vec3::new(-3.9, 3.0, -8.0),
                Vec3::new(0.12, 2.2, 0.7),
                paint(1.0, 0.25, 0.50),
            ),
            (
                Vec3::new(3.95, 2.5, -9.5),
                Vec3::new(0.12, 1.5, 1.6),
                paint(0.20, 0.85, 1.0),
            ),
            (
                Vec3::new(-4.0, 4.6, -16.0),
                Vec3::new(0.12, 1.2, 2.6),
                paint(1.0, 0.62, 0.15),
            ),
            (
                Vec3::new(1.0, 6.5, -39.9),
                Vec3::new(3.6, 1.1, 0.1),
                paint(1.0, 0.35, 0.65),
            ),
        ];
        for (at, size, color) in signs {
            self.add(
                "Sign",
                Shape::Cube,
                at,
                size,
                color,
                Look {
                    glow: 1.0,
                    ..Look::default()
                },
            );
        }
        // Lamps over the way.
        for n in 0..16 {
            let side = if n % 2 == 0 { -1.25 } else { 1.95 };
            let at = Vec3::new(side, 2.35 + 0.12 * (n % 3) as f32, -1.6 - n as f32 * 0.95);
            let glow = Look {
                glow: 1.0,
                ..Look::default()
            };
            self.add(
                "Lamp",
                Shape::Sphere,
                at,
                Vec3::splat(0.11),
                paint(1.0, 0.78, 0.45),
                glow,
            );
        }
    }

    fn person(&mut self, name: &str, person: &Person, at: Vec3) -> f32 {
        let file = person.to_glb().expect("a file");
        let model = Arc::new(Model::read(file).expect("it was just made"));
        let tall = model.size().y;
        let clips = model.clips().iter();
        let stands = clips
            .enumerate()
            .find(|(_, clip)| clip.name() == "Idle")
            .map(|(n, _)| n);
        let id = self
            .project
            .add_model(model, name, at + UP)
            .expect("room for one");
        if let Some(clip) = stands {
            let stands = Edit::Perform {
                id,
                clip,
                frame: 0,
                repeat: true,
            };
            self.project.edit(stands).expect("it is theirs");
        }
        tall
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let to = args.first().map_or("portrait.png", String::as_str);
    let number = |at: usize, usual: f32| args.get(at).and_then(|n| n.parse().ok()).unwrap_or(usual);
    let mut nix = nix();
    if args.get(1).is_some_and(|style| style == "simple") {
        nix.style = Style::Simple;
    }
    if let Some(name) = args.get(2) {
        nix.hair = Hair::ALL.into_iter().find(|hair| hair.name() == name);
    }
    let distance = number(4, 0.62);
    let mut stage = Stage {
        project: Project::default(),
    };
    let tall = stage.person("Nix", &nix, Vec3::ZERO);
    stage.city();
    let guest = Vec3::new(1.05, 0.0, -5.2);
    let high = stage.person("Astronaut", &astronaut(), guest);
    let helmet = Look {
        shine: 1.0,
        roughness: Some(0.1),
        ..Look::default()
    };
    let on = guest + Vec3::new(0.0, high - 0.12, 0.03);
    stage.add(
        "Helmet",
        Shape::Sphere,
        on,
        Vec3::splat(0.40),
        paint(0.88, 0.89, 0.92),
        helmet,
    );
    let visor = Look {
        metallic: 1.0,
        ..helmet
    };
    let on = on + Vec3::new(0.0, 0.0, 0.05);
    stage.add(
        "Visor",
        Shape::Sphere,
        on,
        Vec3::new(0.33, 0.27, 0.35),
        paint(0.75, 0.45, 0.20),
        visor,
    );

    let mut project = stage.project;
    let mut light = project.document().light();
    light.toward = Vec3::new(0.75, 0.62, 0.72);
    light.color = paint(1.0, 0.90, 0.78);
    light.intensity = 1.25;
    light.ambient = 0.46;
    let behind = LocalLight::point(
        UP + Vec3::new(-1.0, tall + 0.35, -0.9),
        paint(1.0, 0.55, 0.75),
        2.2,
        4.0,
    );
    let mut sky = Sky::new(SkyKind::Day);
    sky.fog = 0.25;
    let post = PostProcess {
        dof_aperture: 1.0,
        dof_max_blur: number(6, 1200.0) / 46.0,
        saturation: 1.06,
        ..PostProcess::portrait_dof(distance - 0.09)
    };
    for edit in [
        Edit::SetLight(light),
        Edit::SetLights(vec![behind]),
        Edit::SetSky(Some(sky)),
        Edit::SetSsr(0.8),
        Edit::SetPost(post),
    ] {
        project.edit(edit).expect("all of it is fine");
    }
    let camera = OrbitCamera {
        target: UP + Vec3::Y * (tall * 0.905 + number(5, 0.0)),
        yaw: number(3, 0.22),
        pitch: 0.03,
        distance,
        ..OrbitCamera::default()
    };
    let place = Edit::PlaceCamera {
        frame: 0,
        position: camera.eye(),
        target: camera.target,
    };
    project.edit(place).expect("there is none yet");
    let scene = std::path::Path::new(to).with_extension("json");
    std::fs::write(scene, project.document().to_json()).expect("room for it");

    let size = number(6, 1200.0) as u32;
    let shared = SharedScene::default();
    *shared.lock().expect("nobody else has it") = project.document().scene(0.0, camera);
    let mut app = App::new();
    let world = app.world_mut();
    world.insert_resource(WindowArea::new(size as f32, size as f32));
    let mut effects = GpuEffects::new();
    effects.insert(1, Viewport::new(shared));
    world.insert_resource(effects);
    let layout = Layout {
        width: Size::Fill,
        height: Size::Fill,
        ..Layout::column()
    };
    world.spawn((layout, EffectSlot::new(1)));
    let mut exporter = Exporter::new().expect("a graphics adapter");
    app.update();
    let frame = rndr_paint::frame(&mut app);
    let image = exporter.render_frame(Some(app.world()), &frame, size, size, 1.0);
    let png = rndr_render::encode_png(&image.expect("a picture")).expect("a PNG");
    std::fs::write(to, png).expect("room for it");
}
