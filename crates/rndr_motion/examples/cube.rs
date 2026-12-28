//! A lit cube with a live canvas on its front.
//!
//! Drag on the canvas to draw on it, drag anywhere else to orbit, scroll to
//! zoom. Space stops the turning, C clears the drawing.
//!
//! `cargo run -p rndr_motion --example cube`
//!
//! `--snap FILE.png` draws one frame without a window, after sending the same
//! pointer input a person would.
use std::error::Error;
use std::sync::Arc;
use std::time::Duration;

use rndr_core::clock::ManualClock;
use rndr_core::{
    set_parent, Absolute, App, Color, EffectSlot, Input, Key, Label, Layout, LogicalSize,
    PointerButton, Rect, Schedule, Size, TextEngine, TextStyle, Time, Viewport as WindowArea,
    WindowConfig, World,
};
use rndr_motion::glam::{Quat, Vec3};
use rndr_motion::{Cube, Face, FaceCanvas, Light, Scene3d, SharedScene, Viewport};
use rndr_paint::{Affine, Canvas, Cap, FillRule, Join, Path, PathGradient, Stroke, TextSource};
use rndr_render::{encode_png, Exporter, GpuEffects, ParleyText};

const WINDOW: (f32, f32) = (960.0, 640.0);
const VIEWPORT: u64 = 1;
/// The canvas is square, in its own units.
const SIDE: f32 = 400.0;

const INK: Color = Color::rgb(0.09, 0.09, 0.14);
const PAPER: Color = Color::rgb(0.97, 0.96, 0.93);
const CORAL: Color = Color::rgb(1.0, 0.42, 0.34);
const VIOLET: Color = Color::rgb(0.47, 0.36, 0.98);
const TEAL: Color = Color::rgb(0.1, 0.74, 0.7);

/// What a held button is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Drag {
    #[default]
    None,
    Orbit([f32; 2]),
    Draw,
}

struct Demo {
    scene: SharedScene,
    strokes: Vec<Vec<[f32; 2]>>,
    drag: Drag,
    turning: bool,
    turn: f32,
    last: Duration,
}

fn build(app: &mut App) {
    let scene = SharedScene::default();
    {
        let mut scene = scene.lock().unwrap();
        *scene = Scene3d {
            light: Light::default(),
            floor: rndr_motion::Floor::Grid,
            ..Scene3d::default()
        };
        scene.camera.target = Vec3::Y * 0.72;
        scene.camera.yaw = 0.5;
        scene.camera.pitch = 0.32;
        scene.camera.distance = 3.4;
        scene.cubes.push(Cube {
            position: Vec3::Y * 0.8,
            color: Color::rgb(0.36, 0.38, 0.5),
            ..Cube::default()
        });
    }
    let world = app.world_mut();
    world.insert_resource::<Arc<dyn TextEngine>>(Arc::new(ParleyText::bundled()));
    let mut effects = GpuEffects::new();
    effects.insert(VIEWPORT, Viewport::new(Arc::clone(&scene)));
    world.insert_resource(effects);
    world.insert_resource(Demo {
        scene,
        strokes: Vec::new(),
        drag: Drag::None,
        turning: true,
        turn: 0.0,
        last: Duration::ZERO,
    });
    let fill = || Layout {
        width: Size::Fill,
        height: Size::Fill,
        ..Layout::column()
    };
    let root = world.spawn((fill(), Color::rgb(0.075, 0.08, 0.11)));
    let view = world.spawn((
        fill(),
        Absolute::fill(0.0),
        EffectSlot::new(VIEWPORT).animated(),
    ));
    set_parent(world, view, root);
    let help = world.spawn((
        Layout::column(),
        Absolute {
            left: Some(20.0),
            bottom: Some(18.0),
            ..Absolute::default()
        },
        Label::new("Draw on the canvas  ·  drag to orbit  ·  scroll to zoom  ·  space to stop  ·  C to clear"),
        TextStyle {
            size: 13.0,
            ..TextStyle::default()
        },
    ));
    set_parent(world, help, root);
    app.add_system(Schedule::Update, step);
}

/// Input, then motion, then a fresh recording of the canvas.
fn step(world: &mut World) {
    let input = world.resource::<Input>().cloned().unwrap_or_default();
    let now = world.resource::<Time>().map_or(Duration::ZERO, |t| t.now);
    let (width, height) = world
        .resource::<WindowArea>()
        .map_or(WINDOW, |v| (v.width, v.height));
    let aspect = width / height.max(1.0);
    let at = |p: [f32; 2]| [p[0] / width.max(1.0), p[1] / height.max(1.0)];

    let Some(demo) = world.resource_mut::<Demo>() else {
        return;
    };
    let shared = Arc::clone(&demo.scene);
    let mut scene = shared.lock().unwrap();
    let on_canvas = |scene: &Scene3d, point| {
        scene
            .pick(at(point), aspect)
            .filter(|hit| hit.face == Face::Front)
            .map(|hit| hit.uv.map(|v| v * SIDE))
    };

    let pointer = input.pointer;
    if pointer.pressed && pointer.button == PointerButton::Left {
        let start = pointer.press_at.unwrap_or(pointer.position);
        demo.drag = match on_canvas(&scene, start) {
            Some(point) => {
                demo.strokes.push(vec![point]);
                Drag::Draw
            }
            None => Drag::Orbit(start),
        };
    }
    match demo.drag {
        Drag::None => {}
        Drag::Orbit(last) => {
            let moved = [0, 1].map(|axis| pointer.position[axis] - last[axis]);
            scene.camera.orbit(-moved[0] * 0.008, moved[1] * 0.008);
            demo.drag = Drag::Orbit(pointer.position);
        }
        Drag::Draw => match (on_canvas(&scene, pointer.position), demo.strokes.last_mut()) {
            (Some(point), Some(stroke)) if stroke.last() != Some(&point) => stroke.push(point),
            _ => {}
        },
    }
    if !pointer.down {
        demo.drag = Drag::None;
    }
    if input.scroll[1] != 0.0 {
        scene.camera.zoom((-input.scroll[1] * 0.002).exp());
    }
    if input.chars.contains(' ') {
        demo.turning = !demo.turning;
    }
    if input.chars.contains(['c', 'C']) || input.key == Some(Key::Escape) {
        demo.strokes.clear();
    }

    // The canvas holds still under the pen.
    let passed = now.saturating_sub(demo.last).as_secs_f32().min(0.1);
    demo.last = now;
    if demo.turning && demo.drag != Drag::Draw {
        demo.turn += passed * 0.35;
    }
    let turn = demo.turn;
    let strokes = std::mem::take(&mut demo.strokes);
    let canvas = FaceCanvas::new(draw(world, now.as_secs_f32(), &strokes), SIDE, SIDE);
    if let Some(demo) = world.resource_mut::<Demo>() {
        demo.strokes = strokes;
    }
    let cube = &mut scene.cubes[0];
    cube.rotation = Quat::from_rotation_y(turn);
    cube.canvases.insert(Face::Front, canvas);
}

fn draw(world: &World, seconds: f32, strokes: &[Vec<[f32; 2]>]) -> rndr_paint::Scene {
    let mut c = Canvas::new();
    let whole = Rect {
        x: 0.0,
        y: 0.0,
        w: SIDE,
        h: SIDE,
    };
    c.fill(Path::round_rect(whole, 0.0), PAPER, FillRule::NonZero);
    let text = |c: &mut Canvas, words: String, size: f32, weight, y, color| {
        c.text(
            world,
            TextSource {
                text: words,
                style: TextStyle {
                    size,
                    weight,
                    ..TextStyle::default()
                },
                spans: Vec::new(),
                max_width: SIDE - 56.0,
                origin: [28.0, y],
                color,
            },
        );
    };
    text(&mut c, "Live canvas".into(), 40.0, 700, 24.0, INK);
    text(
        &mut c,
        format!("Redrawn every frame  ·  {seconds:.1}s"),
        15.0,
        400,
        76.0,
        INK.with_alpha(0.6),
    );
    // Petals turning about the middle of the face.
    for (index, color) in [CORAL, VIOLET, TEAL].into_iter().enumerate() {
        let angle = seconds * 0.8 + index as f32 * std::f32::consts::TAU / 3.0;
        c.push_transform(Affine::rotate(angle).then(Affine::translate(SIDE * 0.5, 232.0)));
        let reach = 62.0 + 10.0 * (seconds * 1.7 + index as f32).sin();
        c.fill_gradient(
            Path::ellipse([reach, 0.0], [54.0, 34.0]),
            PathGradient::linear(
                [reach - 54.0, 0.0],
                [reach + 54.0, 0.0],
                vec![
                    rndr_core::GradientStop {
                        offset: 0.0,
                        color: color.with_alpha(0.35),
                    },
                    rndr_core::GradientStop { offset: 1.0, color },
                ],
            ),
            FillRule::NonZero,
        );
        c.pop_transform();
    }
    let pen = Stroke::solid(7.0)
        .with_cap(Cap::Round)
        .with_join(Join::Round);
    for stroke in strokes {
        let mut path = Path::builder();
        path.move_to(stroke[0]);
        // A tap is a dot.
        path.line_to([stroke[0][0] + 0.01, stroke[0][1]]);
        for point in &stroke[1..] {
            path.line_to(*point);
        }
        c.stroke(path.build(), INK, pen.clone());
    }
    c.into_scene()
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut app = App::new();
    build(&mut app);
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None => {
            app.world_mut().insert_resource(WindowConfig {
                title: "rndr motion".into(),
                size: LogicalSize::new(WINDOW.0, WINDOW.1),
                ..WindowConfig::default()
            });
            rndr_render::run(app);
            Ok(())
        }
        Some("--snap") => snap(app, args.get(1).ok_or("--snap needs a file")?),
        Some(other) => Err(format!("unknown option `{other}`").into()),
    }
}

fn snap(mut app: App, path: &str) -> Result<(), Box<dyn Error>> {
    let clock = Arc::new(ManualClock::new());
    app.set_clock(Arc::clone(&clock) as Arc<dyn rndr_core::clock::Clock>);
    app.world_mut().insert_resource(WindowArea {
        scale: 2.0,
        ..WindowArea::new(WINDOW.0, WINDOW.1)
    });
    let mut frame = |input: Input| {
        clock.advance(Duration::from_millis(16));
        app.world_mut().insert_resource(input);
        app.update();
    };
    for _ in 0..30 {
        frame(Input::default());
    }
    // A wave drawn across the lower part of the face.
    for step in 0..=40 {
        let t = step as f32 / 40.0;
        let mut input = Input::default();
        input.pointer.position = [
            385.0 + 150.0 * t,
            408.0 - 10.0 * t + 14.0 * (t * 18.0).sin(),
        ];
        input.pointer.pressed = step == 0;
        input.pointer.down = step < 40;
        input.pointer.released = step == 40;
        frame(input);
    }
    let painted = rndr_paint::frame(&mut app);
    let image = Exporter::new()?.render_frame(
        Some(app.world()),
        &painted,
        WINDOW.0 as u32 * 2,
        WINDOW.1 as u32 * 2,
        2.0,
    )?;
    std::fs::write(path, encode_png(&image)?)?;
    Ok(())
}
