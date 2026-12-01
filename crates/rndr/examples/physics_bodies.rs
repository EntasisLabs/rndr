//! Free inertia with `physics::Body`: throw a puck and it coasts, slowing
//! with friction, and bounces off the walls of its tray. Each puck has a
//! different wall: a lively bounce, a dead stop, and a spring that runs
//! past the wall and settles back. Pucks lift while held.
//!
//! `--capture PATH` writes a 2x PNG strip: three pucks kicked at once, then
//! three moments of their coasts.
use rndr::light::Elevation;
use rndr::motion::Spring;
use rndr::physics::{self, Body, Draggable, Walls};
use rndr::ui::{self, Typography};
use rndr::*;
use std::time::Duration;

const W: f32 = 820.;
const H: f32 = 480.;
const TRAY: [f32; 2] = [720., 360.];
const PUCK: f32 = 64.;

struct Pucks(Vec<Entity>);

fn build() -> App {
    let mut app = App::new();
    app.add_plugin(ui::UiPlugin);
    let w = app.world_mut();
    w.insert_resource(Viewport::new(W, H));
    #[cfg(feature = "parley")]
    w.insert_resource::<std::sync::Arc<dyn TextEngine>>(std::sync::Arc::new(ParleyText::bundled()));
    let root = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            padding: 24.,
            gap: 12.,
            ..Layout::column()
        },
        Align {
            items: Items::Center,
            ..Align::default()
        },
        Color::rgb(0.86, 0.87, 0.90),
    ));
    let title = ui::text(w, root, "Throw a puck", Typography::Emphasis).unwrap();
    w.insert(
        title,
        Label::new("Throw a puck").with_color(Color::rgb(0.25, 0.27, 0.32)),
    );
    let tray = w.spawn((
        Layout {
            width: Size::Px(TRAY[0]),
            height: Size::Px(TRAY[1]),
            ..Layout::column()
        },
        Radius(28.),
        CornerSmoothing::CONTINUOUS,
        Color::rgb(0.93, 0.94, 0.96),
        Border {
            color: Color::rgb(0.80, 0.82, 0.86),
            width: 1.,
        },
    ));
    set_parent(w, tray, root);
    // Keep pucks clear of the tray's edges and rounded corners.
    let inset = 14.;
    let max = [TRAY[0] - PUCK - inset, TRAY[1] - PUCK - inset];
    let mut pucks = Vec::new();
    for (i, (color, walls)) in [
        (Color::rgb(0.30, 0.45, 0.95), Walls::Bounce(0.7)),
        (Color::rgb(0.95, 0.45, 0.30), Walls::Stop),
        (
            Color::rgb(0.30, 0.75, 0.55),
            Walls::Spring(Spring::new(0.4, 0.0)),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let puck = w.spawn((
            Layout {
                width: Size::Px(PUCK),
                height: Size::Px(PUCK),
                ..Layout::column()
            },
            Absolute {
                left: Some(0.),
                top: Some(0.),
                ..Absolute::default()
            },
            Radius(PUCK * 0.5),
            color,
            Elevation(4.),
            Draggable::new().lift(16.),
        ));
        w.insert(puck, Body::new().bounds([inset, inset], max).walls(walls));
        set_parent(w, puck, tray);
        // Start spread out down the left side.
        let y = 40. + i as f32 * 100.;
        motion::set(w, puck, motion::Prop::X, 40.);
        motion::set(w, puck, motion::Prop::Y, y.min(max[1]));
        pucks.push(puck);
    }
    w.insert_resource(Pucks(pucks));
    app
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let mut app = build();
    if let Some(i) = args.iter().position(|a| a == "--capture") {
        let clock = std::sync::Arc::new(ManualClock::new());
        app.set_clock(clock.clone());
        app.world_mut()
            .resource_mut::<Input>()
            .unwrap()
            .pointer
            .position = [-100., -100.];
        for _ in 0..3 {
            app.update();
        }
        let pucks = app.world().resource::<Pucks>().unwrap().0.clone();
        // The same kick for all three: right and a little down.
        for &p in &pucks {
            physics::impulse(app.world_mut(), p, [2200., 260.]);
        }
        let mut exporter = rndr::Exporter::new()?;
        let (fw, fh) = (2 * W as u32, 2 * H as u32);
        let moments = [0u64, 300, 700, 2600];
        let mut strip = Vec::new();
        let mut elapsed = 0;
        for at in moments {
            while elapsed < at {
                let step = (at - elapsed).min(16);
                clock.advance(Duration::from_millis(step));
                elapsed += step;
                app.update();
            }
            app.update();
            let frame = rndr_paint::frame(&mut app);
            let image = exporter.render_frame(Some(app.world()), &frame, fw, fh, 2.)?;
            strip.extend_from_slice(&image.rgba);
        }
        let image = rndr::RgbaImage {
            width: fw,
            height: fh * moments.len() as u32,
            rgba: strip,
        };
        std::fs::write(
            args.get(i + 1).ok_or("capture path required")?,
            rndr::encode_png(&image)?,
        )?;
    } else {
        app.world_mut().insert_resource(WindowConfig {
            title: "RNDR — Bodies".into(),
            size: LogicalSize::new(W, H),
            ..Default::default()
        });
        rndr::run(app);
    }
    Ok(())
}
