//! Apps that run on sheets of glass, until someone turns off the light.

use std::f32::consts::TAU;
use std::sync::Arc;
use std::time::Duration;

use rndr_core::clock::ManualClock;
use rndr_core::{App, Color, Layout, Size, TextEngine, World};
use rndr_motion::glam::{Quat, Vec3};
use rndr_motion::{
    Face, FaceCanvas, Floor, Light, LocalLight, Look, Make, PostProcess, Scene3d, Shape, Sky,
    SkyKind,
};
use rndr_ui::{apply_theme_bridge, Appearance, Token, UiPlugin, UiRecipe, UiStyle, UiTheme};

use crate::film::{Film, Frame, Letters, Side, Title};
use crate::making::{
    between, blend, block, camera, chance, during, land, matte, mix, ring, smooth, solid, way,
    Piece,
};
use crate::score::Score;
use crate::style::ink;

mod apps;
use apps::{Lives, DARK};

pub(super) const TITLE: Title = Title {
    id: "interface",
    poster: include_bytes!("../../posters/interface.jpg"),
    name: "Interface",
    line: "Seven apps, all running, each on a sheet of glass. Then someone turns off the light.",
    made_with: "Real apps, painted onto a 3D scene as they change",
    seconds: 26.0,
    best: 20.0,
    make: || Box::new(Interface::new()),
    music,
};

/// An app in a window that isn't there.
struct Screen {
    app: App,
    clock: Arc<ManualClock>,
    /// How long it has been running.
    at: f32,
    dark: bool,
    live: fn(&mut World, f32),
    /// How it looked last.
    picture: Option<FaceCanvas>,
}

/// How many times a second an app is drawn. They take turns, so that a frame of the film
/// has only a few of them to do.
const RATE: f32 = 30.0;

impl Screen {
    fn new<A: Lives + Default>(size: [f32; 2], text: Arc<dyn TextEngine>) -> Self {
        let mut app = App::new();
        let clock = Arc::new(ManualClock::new());
        app.set_clock(Arc::clone(&clock) as Arc<dyn rndr_core::clock::Clock>);
        app.add_plugin(UiPlugin);
        let world = app.world_mut();
        // Its letters are drawn with those of the film.
        world.insert_resource(text);
        world.insert_resource(rndr_core::Viewport::new(size[0], size[1]));
        apply_theme_bridge(world, UiTheme::default());
        let layout = Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        };
        // A window has a colour of its own. This one has to bring it.
        let ground = UiRecipe(UiStyle {
            background: Some(Token::Canvas.into()),
            ..UiStyle::default()
        });
        let root = world.spawn((layout, ground));
        rndr_kit::mount(&mut app, root, A::default());
        // So that everything has its size before anything happens to it.
        app.update();
        Self {
            app,
            clock,
            at: 0.0,
            dark: false,
            picture: None,
            live: |world, at| {
                rndr_kit::update(world, |app: &mut A| app.live(at));
            },
        }
    }

    /// Let it run up to `at`, and draw it if that is new.
    fn show(&mut self, at: f32, dark: bool, size: [f32; 2]) -> FaceCanvas {
        if self.dark != dark {
            self.dark = dark;
            self.picture = None;
            let appearance = if dark {
                Appearance::Dark
            } else {
                Appearance::Light
            };
            let theme = UiTheme {
                appearance,
                ..UiTheme::default()
            };
            apply_theme_bridge(self.app.world_mut(), theme);
        }
        if at > self.at {
            self.picture = None;
        }
        // What moves in it needs small steps, but only at the end.
        while at > self.at + 1.0 / RATE {
            let left = at - self.at;
            // A second is enough for whatever moves in it to come to rest.
            self.pass((left - 1.2).max(1.0 / RATE));
            self.app.update();
        }
        if let Some(picture) = &self.picture {
            return picture.clone();
        }
        self.pass((at - self.at).max(1e-4));
        let scene = rndr_paint::frame(&mut self.app).into_scene();
        let picture = FaceCanvas::new(scene, size[0], size[1]);
        self.picture = Some(picture.clone());
        picture
    }

    fn pass(&mut self, seconds: f32) {
        self.at += seconds;
        self.clock.advance(Duration::from_secs_f32(seconds));
        (self.live)(self.app.world_mut(), self.at);
    }
}

/// How an app is started.
type Start = fn([f32; 2], Arc<dyn TextEngine>) -> Screen;

/// A sheet with an app on it.
struct Sheet {
    start: Start,
    /// Points, as in a window.
    size: [f32; 2],
    at: Vec3,
    /// How far it is turned to the middle.
    turn: f32,
    glass: Piece,
    screen: Option<Screen>,
}

/// Metres for a point.
const POINT: f32 = 0.005;

struct Interface {
    sheets: Vec<Sheet>,
    hoop: Piece,
}

impl Interface {
    fn new() -> Self {
        let sheet = |start: Start, size: [f32; 2], at: [f32; 3], turn: f32| Sheet {
            start,
            size,
            at: Vec3::from_array(at),
            turn,
            glass: Piece::cut(
                block([0.0; 2], size.map(|side| side * POINT), 0.12),
                Vec::new(),
                Make::Standing,
                0.05,
                0.4,
            ),
            screen: None,
        };
        Self {
            sheets: vec![
                sheet(
                    Screen::new::<apps::Settings>,
                    [360.0, 480.0],
                    [0.0, 0.0, 1.3],
                    0.0,
                ),
                sheet(
                    Screen::new::<apps::Sales>,
                    [680.0, 440.0],
                    [-3.05, 1.15, 0.1],
                    0.3,
                ),
                sheet(
                    Screen::new::<apps::Code>,
                    [600.0, 540.0],
                    [2.9, 0.95, 0.1],
                    -0.3,
                ),
                sheet(
                    Screen::new::<apps::Player>,
                    [340.0, 540.0],
                    [-4.7, -0.7, 1.7],
                    0.55,
                ),
                sheet(
                    Screen::new::<apps::Chat>,
                    [360.0, 560.0],
                    [4.7, -0.65, 1.7],
                    -0.55,
                ),
                sheet(
                    Screen::new::<apps::Week>,
                    [720.0, 460.0],
                    [0.0, 2.75, -1.3],
                    0.0,
                ),
                sheet(
                    Screen::new::<apps::Trains>,
                    [430.0, 300.0],
                    [-2.35, -1.75, 1.5],
                    0.2,
                ),
            ],
            hoop: Piece::cut(
                ring([0.0; 2], 1.0, 40),
                vec![ring([0.0; 2], 0.8, 40)],
                Make::Standing,
                0.2,
                0.5,
            ),
        }
    }
}

impl Film for Interface {
    fn shoot(&mut self, at: f32, world: &World, scene: &mut Scene3d) {
        let night = smooth(DARK, DARK + 1.8, at);
        let day = |light: u32, dark: u32| blend(ink(light), ink(dark), night);
        scene.sky = Some(Sky {
            kind: SkyKind::Sunset,
            top: day(0xaab8d4, 0x0a0d1a),
            horizon: day(0xd9d2d6, 0x10122a),
            ground: day(0xa9b3c8, 0x07080f),
            fog: 0.0,
        });
        scene.light = Light {
            color: day(0xfff4e6, 0x8ea6ff),
            intensity: mix(0.75, 0.35, night),
            ambient: mix(0.62, 0.5, night),
            softness: 0.6,
            ..Light::default()
        }
        .at_angles([28.0, 46.0]);
        scene.floor = Floor::None;
        scene.ao_strength = 0.6;
        scene.soft_penumbra = 1.0;
        scene.exposure = mix(-0.1, 0.1, night);
        scene.cubes.clear();
        scene.lights.clear();

        let asked = self.sheets[0].at;
        let text = world.resource::<Arc<dyn TextEngine>>();
        let count = self.sheets.len() as f32;
        for (order, sheet) in self.sheets.iter_mut().enumerate() {
            let n = order as f32;
            // The dark goes out from where it was asked for.
            let dark = at >= DARK + 0.12 + sheet.at.distance(asked) * 0.12;
            if sheet
                .screen
                .as_ref()
                .is_some_and(|screen| screen.at > at + 0.5 / RATE)
            {
                sheet.screen = None;
            }
            let Some(text) = text else { continue };
            let start = sheet.start;
            let size = sheet.size;
            let screen = sheet
                .screen
                .get_or_insert_with(|| start(size, Arc::clone(text)));
            let turn = n / count / RATE;
            let tick = ((at - turn) * RATE).floor() / RATE + turn;
            let picture = screen.show(tick.max(0.0), dark, size);
            let float = Vec3::new(
                0.0,
                (at * 0.7 + n * 1.3).sin() * 0.04,
                (at * 0.5 + n * 2.1).sin() * 0.05,
            );
            let sway = Quat::from_rotation_y(sheet.turn + (at * 0.4 + n).sin() * 0.015);
            let look = Look {
                glow: mix(0.0, 0.35, night),
                clearcoat: 0.35,
                ..matte(0.5)
            };
            let mut glass =
                sheet
                    .glass
                    .at(sheet.at + float, sway, 1.0, day(0xf4f5f8, 0x16171d), look);
            glass.canvases.insert(Face::Front, picture);
            scene.cubes.push(glass);
        }

        // Things to play with, far behind.
        let colors = [0xff6f61, 0x4f7cff, 0xffc247, 0x3cc7a4, 0xa06bff];
        for ball in 0..16_u32 {
            let n = ball as f32;
            let place = Vec3::new(
                between(ball, -9.0, 9.0),
                between(ball + 30, -3.6, 5.4) + (at * 0.4 + n).sin() * 0.25,
                between(ball + 60, -7.5, -2.6),
            );
            let size = between(ball + 90, 0.25, 1.15);
            let color = ink(colors[ball as usize % 5]);
            let look = Look {
                clearcoat: 1.0,
                ..matte(0.3)
            };
            if ball % 3 == 0 {
                let turn =
                    Quat::from_rotation_y(at * 0.3 + n) * Quat::from_rotation_x(chance(ball) * TAU);
                scene
                    .cubes
                    .push(self.hoop.at(place, turn, size * 0.8, color, look));
            } else {
                scene
                    .cubes
                    .push(solid(Shape::Sphere, place, Vec3::splat(size), color, look));
            }
        }
        for (x, color) in [(-7.0, 0xff4f9a), (7.0, 0x3f7bff)] {
            let place = Vec3::new(x, 1.5, -3.5);
            scene
                .lights
                .push(LocalLight::point(place, ink(color), 9.0 * night, 12.0).without_shadows());
        }

        let eye = way(
            &[
                (0.0, Vec3::new(1.3, 1.7, 3.0)),
                (4.2, Vec3::new(1.5, 0.9, 4.2)),
                (7.6, Vec3::new(-2.9, 0.5, 6.0)),
                (10.8, Vec3::new(-1.0, 0.5, 4.6)),
                (14.8, Vec3::new(0.3, 0.2, 5.0)),
                (20.0, Vec3::new(0.0, 0.6, 11.4)),
                (26.0, Vec3::new(0.0, 0.6, 12.2)),
            ],
            at,
        );
        let target = way(
            &[
                (0.0, Vec3::new(2.3, 1.6, 0.0)),
                (4.2, Vec3::new(2.8, 0.9, 0.1)),
                (7.6, Vec3::new(-3.9, 0.1, 1.2)),
                (10.8, Vec3::new(0.0, 0.2, 1.3)),
                (14.8, Vec3::new(0.0, 0.2, 1.3)),
                (20.0, Vec3::new(0.0, 0.55, 0.0)),
                (26.0, Vec3::new(0.0, 0.55, 0.0)),
            ],
            at,
        );
        scene.camera = camera(eye, target, 34.0);
        scene.post = PostProcess {
            dof_focus_distance: eye.distance(target),
            dof_aperture: mix(0.42, 0.1, land(14.6, 20.0, at)),
            dof_max_blur: 12.0,
            vignette: 0.2,
            film_grain: 0.015,
            contrast: 1.04,
            saturation: 1.05,
            grain_time: at,
            ..PostProcess::neutral()
        };
    }

    fn draw(&self, at: f32, frame: &mut Frame<'_>) {
        let shown = during(20.4, 25.6, 1.2, at);
        let letters = Letters::new(44.0, 300).apart(0.4);
        frame.write(
            "INTERFACE",
            [0.0, 470.0],
            Side::Middle,
            letters,
            Color::WHITE.with_alpha(0.94 * shown),
        );
    }
}

fn music(score: &mut Score) {
    // Light at first, then the same in the dark.
    let bright = [60.0, 64.0, 67.0, 71.0, 74.0, 71.0, 67.0, 64.0];
    let deep = [57.0, 60.0, 64.0, 67.0, 72.0, 67.0, 64.0, 60.0];
    for step in 0..92 {
        let at = 0.4 + step as f32 * 0.27;
        if (DARK - 0.7..DARK + 0.5).contains(&at) {
            continue;
        }
        let notes = if at < DARK { &bright } else { &deep };
        let high = if (step / 8) % 2 == 0 { 0.0 } else { 5.0 };
        let loud = 0.2 + 0.08 * ((step % 4 == 0) as u8 as f32);
        score.pluck(
            notes[step % 8] + high,
            at,
            loud,
            (step as f32 * 0.8).sin() * 0.5,
        );
    }
    score.pad(&[48.0, 60.0, 64.0, 67.0], 0.0, 7.4, 0.4, 0.6);
    score.pad(&[53.0, 60.0, 65.0, 69.0], 6.6, 7.0, 0.4, 0.65);
    score.tick(DARK, 1500.0, 0.7, 0.0);
    score.drum(DARK + 0.1, 0.9);
    score.pad(&[33.0, 45.0, 57.0, 60.0, 64.0], DARK + 0.1, 6.4, 0.65, 0.35);
    score.pad(&[41.0, 53.0, 57.0, 60.0, 67.0], 19.6, 6.4, 0.65, 0.55);
    for beat in 0..18 {
        score.drum(DARK + 0.92 + beat as f32 * 0.54, 0.4);
    }
}
