//! Feedback widgets from `rndr::ui`: progress bars and rings, a spinner and
//! loading skeletons, on a glass card and a solid card. Press Space to step
//! the progress values.
//!
//! `--capture PATH` writes a 2x PNG partway through the loops;
//! `--reduced` turns on reduced motion (loops hold still).
use rndr::motion::MotionSettings;
use rndr::ui::{
    self, FeedbackHandle, ProgressBar, ProgressRing, Skeleton, Spinner, SurfaceAppearance, Token,
    UiId,
};
use rndr::*;
use rndr_paint::{Canvas, CanvasPainter, CanvasRegistry, FillRule, Path};
use std::time::Duration;

const W: f32 = 640.;
const H: f32 = 400.;

struct Waves;
impl CanvasPainter for Waves {
    fn paint(&self, _: &World, c: &mut Canvas) {
        let band = |c: &mut Canvas, y0: f32, amp: f32, phase: f32, color: Color| {
            let mut p = Path::builder();
            p.move_to([-20., H + 20.]).line_to([-20., y0]);
            let y = |x: f32| y0 + amp * ((x / W) * std::f32::consts::TAU + phase).sin();
            for i in 0..8 {
                let x0 = -20. + (W + 40.) * i as f32 / 8.;
                let x1 = -20. + (W + 40.) * (i + 1) as f32 / 8.;
                let xm = (x0 + x1) * 0.5;
                p.quad_to([xm, 2. * y(xm) - 0.5 * (y(x0) + y(x1))], [x1, y(x1)]);
            }
            p.line_to([W + 20., H + 20.]).close();
            c.fill(p.build(), color, FillRule::NonZero);
        };
        band(c, 70., 60., 0.6, Color::rgba(0.20, 0.45, 0.55, 0.35));
        band(c, 210., 50., 2.4, Color::rgba(0.12, 0.22, 0.38, 0.30));
        band(c, 290., 40., 4.1, Color::rgba(0.42, 0.30, 0.52, 0.30));
    }
}

/// Values the progress widgets show.
struct Demo {
    step: usize,
    progress: Vec<FeedbackHandle>,
}
const STEPS: [f32; 4] = [0.35, 0.6, 0.85, 1.0];

fn column(w: &mut World, parent: Entity, gap: f32) -> Entity {
    let e = w.spawn((Layout {
        width: Size::Fill,
        gap,
        ..Layout::column()
    },));
    set_parent(w, e, parent);
    e
}
fn row(w: &mut World, parent: Entity) -> Entity {
    let e = w.spawn((
        Layout {
            width: Size::Fill,
            gap: 18.,
            ..Layout::row()
        },
        Align {
            items: Items::Center,
            ..Default::default()
        },
    ));
    set_parent(w, e, parent);
    e
}

/// One card: bars, rings, a spinner and a skeleton block.
fn card(w: &mut World, parent: Entity, key: u64, glass: bool) -> Vec<FeedbackHandle> {
    let card = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            padding: 22.,
            gap: 18.,
            ..Layout::column()
        },
        Radius(26.),
        CornerSmoothing::CONTINUOUS,
    ));
    w.insert(
        card,
        if glass {
            SurfaceAppearance::glass(Material::glass().roughness(0.3), Token::Content)
        } else {
            SurfaceAppearance::Solid(Token::Content.into())
        },
    );
    set_parent(w, card, parent);
    let id = |n: u64| UiId(key * 100 + n);
    let bars = column(w, card, 12.);
    let a = ProgressBar::mount(w, bars, id(1), "Uploading", Some(STEPS[0])).unwrap();
    ProgressBar::mount(w, bars, id(2), "Indexing", None).unwrap();
    let rings = row(w, card);
    let b = ProgressRing::mount(w, rings, id(3), "Syncing", Some(STEPS[0]), 36.).unwrap();
    ProgressRing::mount(w, rings, id(4), "Exporting", Some(0.9), 36.).unwrap();
    Spinner::mount(w, rings, id(5), "Loading", 24.).unwrap();
    let lines = column(w, card, 10.);
    Skeleton::mount(w, lines, id(6), Size::Fill, 12.).unwrap();
    Skeleton::mount(w, lines, id(7), Size::Px(180.), 12.).unwrap();
    let tiles = row(w, lines);
    Skeleton::mount(w, tiles, id(8), Size::Px(44.), 44.).unwrap();
    Skeleton::mount(w, tiles, id(9), Size::Fill, 44.).unwrap();
    vec![a, b]
}

fn update(w: &mut World) {
    let space = w.resource::<Input>().is_some_and(|i| {
        i.keys
            .iter()
            .any(|k| !k.released && !k.repeat && k.logical == LogicalKey::Named(NamedKey::Space))
    });
    if !space {
        return;
    }
    let demo = w.resource_mut::<Demo>().unwrap();
    demo.step = (demo.step + 1) % STEPS.len();
    let (value, handles) = (STEPS[demo.step], demo.progress.clone());
    for h in handles {
        h.set_value(w, Some(value)).unwrap();
    }
}

fn build() -> App {
    let mut app = App::new();
    app.add_plugin(ui::UiPlugin);
    let w = app.world_mut();
    w.insert_resource(Viewport::new(W, H));
    #[cfg(feature = "parley")]
    w.insert_resource::<std::sync::Arc<dyn TextEngine>>(std::sync::Arc::new(ParleyText::bundled()));
    ui::apply_theme_bridge(
        w,
        ui::UiTheme {
            appearance: ui::Appearance::Dark,
            ..Default::default()
        },
    );
    let mut registry = CanvasRegistry::new();
    registry.insert(1, Waves);
    w.insert_resource(registry);
    let root = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::row()
        },
        Gradient::Linear {
            angle: -0.9,
            stops: vec![
                GradientStop::new(0., Color::rgb(0.13, 0.20, 0.30)),
                GradientStop::new(0.45, Color::rgb(0.22, 0.42, 0.50)),
                GradientStop::new(1., Color::rgb(0.45, 0.33, 0.50)),
            ],
        },
        Color::rgb(0.2, 0.36, 0.45),
    ));
    let waves = w.spawn((
        Layout {
            width: Size::Px(W),
            height: Size::Px(H),
            ..Layout::column()
        },
        Absolute::fill(0.),
        SurfaceSlot { id: 1 },
    ));
    set_parent(w, waves, root);
    // Absolute too, so it paints over the waves (absolute children paint
    // after in-flow ones, in child order).
    let content = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            padding: 24.,
            gap: 24.,
            ..Layout::row()
        },
        Absolute::fill(0.),
    ));
    set_parent(w, content, root);
    let mut progress = card(w, content, 1, true);
    progress.extend(card(w, content, 2, false));
    w.insert_resource(Demo { step: 0, progress });
    app.add_system(Schedule::Update, update);
    app
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let mut app = build();
    if args.iter().any(|a| a == "--reduced") {
        app.world_mut().insert_resource(MotionSettings {
            reduced_motion: true,
            ..Default::default()
        });
    }
    if let Some(i) = args.iter().position(|a| a == "--capture") {
        let clock = std::sync::Arc::new(ManualClock::new());
        app.set_clock(clock.clone());
        for _ in 0..30 {
            app.update();
            clock.advance(Duration::from_millis(16));
        }
        app.update();
        let frame = rndr_paint::frame(&mut app);
        let mut exporter = rndr::Exporter::new()?;
        let image =
            exporter.render_frame(Some(app.world()), &frame, 2 * W as u32, 2 * H as u32, 2.)?;
        std::fs::write(
            args.get(i + 1).ok_or("capture path required")?,
            rndr::encode_png(&image)?,
        )?;
    } else {
        app.world_mut().insert_resource(WindowConfig {
            title: "RNDR — Feedback".into(),
            size: LogicalSize::new(W, H),
            ..Default::default()
        });
        rndr::run(app);
    }
    Ok(())
}
