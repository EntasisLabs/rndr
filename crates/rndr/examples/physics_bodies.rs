//! Coasting bodies that collide: throw the blue cue puck into the rack.
//! Pucks are `physics::Body` + `physics::Collider`: they coast with
//! friction, bounce off the tray's walls and off each other, keeping
//! momentum. The grey post in the middle is a collider without a body, so
//! it never moves. Drag any puck to shove the others; pucks lift while held
//! and smear with `fx::MotionBlur` when they move fast.
//!
//! `--capture PATH` writes a 2x PNG strip: the break, then three moments
//! as the rack scatters and settles.
use rndr::light::Elevation;
use rndr::physics::{self, Body, Collider, Draggable, Walls};
use rndr::ui::{self, Typography};
use rndr::*;
use std::time::Duration;

const W: f32 = 820.;
const H: f32 = 480.;
const TRAY: [f32; 2] = [720., 360.];
const PUCK: f32 = 48.;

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
    let mut add = |w: &mut World, color: Color, at: [f32; 2]| {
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
        w.insert(
            puck,
            Body::new()
                .bounds([inset, inset], max)
                .walls(Walls::Bounce(0.7)),
        );
        w.insert(puck, Collider::new().restitution(0.9));
        // Fast pucks smear along their path.
        w.insert(puck, rndr::fx::MotionBlur::new());
        set_parent(w, puck, tray);
        motion::set(w, puck, motion::Prop::X, at[0]);
        motion::set(w, puck, motion::Prop::Y, at[1]);
        pucks.push(puck);
    };
    let mid = (TRAY[1] - PUCK) * 0.5;
    add(w, Color::rgb(0.30, 0.45, 0.95), [60., mid]);
    // A triangle rack of six, pointing at the cue.
    let warm = [
        Color::rgb(0.95, 0.45, 0.30),
        Color::rgb(0.98, 0.70, 0.25),
        Color::rgb(0.30, 0.75, 0.55),
        Color::rgb(0.85, 0.40, 0.65),
        Color::rgb(0.55, 0.45, 0.90),
        Color::rgb(0.25, 0.70, 0.80),
    ];
    let mut n = 0;
    for column in 0..3 {
        for row in 0..=column {
            let x = 470. + column as f32 * (PUCK * 0.88);
            let y = mid + (row as f32 - column as f32 * 0.5) * (PUCK + 2.);
            add(w, warm[n], [x, y]);
            n += 1;
        }
    }
    // A fixed post: a collider with no body.
    let post = w.spawn((
        Layout {
            width: Size::Px(56.),
            height: Size::Px(56.),
            ..Layout::column()
        },
        Absolute {
            left: Some(320.),
            top: Some(40.),
            ..Absolute::default()
        },
        Radius(14.),
        CornerSmoothing::CONTINUOUS,
        Color::rgb(0.62, 0.65, 0.71),
    ));
    w.insert(post, Elevation(2.));
    w.insert(post, Collider::new().rect());
    set_parent(w, post, tray);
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
        // Break: the cue straight at the rack's point.
        physics::impulse(app.world_mut(), pucks[0], [2400., 0.]);
        let mut exporter = rndr::Exporter::new()?;
        let (fw, fh) = (2 * W as u32, 2 * H as u32);
        let moments = [0u64, 220, 600, 3000];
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
