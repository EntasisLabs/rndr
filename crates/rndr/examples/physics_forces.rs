//! Forces with `physics::Gravity` and `physics::Tether`.
//!
//! - A badge hangs from a pin on a springy string. Drag the pin and the
//!   badge swings after it; drag the badge and let go to set it swinging.
//! - Blocks fall into a box and stack. Pull one out from under the others
//!   and the ones above it fall; throw one back up, or into the pile.
//!
//! Everything lifts while held and smears when it moves fast. The tuning
//! panel on the right adjusts gravity, bounce, the string and motion blur
//! while it runs; Copy values puts them on the clipboard.
//!
//! `--capture PATH` writes a 2x PNG strip: the blocks falling and the pin
//! pulled aside, then three moments as everything settles.
use rndr::fx::MotionBlur;
use rndr::light::Elevation;
use rndr::physics::{Anchor, Body, Collider, Draggable, Gravity, Tether, Walls};
use rndr::ui::{self, Typography};
use rndr::*;
use std::time::Duration;

const W: f32 = 1240.;
const H: f32 = 520.;
const BOX: [f32; 2] = [420., 380.];
const BLOCK: f32 = 56.;

struct Scene {
    pin: Entity,
    badge: Entity,
    blocks: Vec<Entity>,
}

/// Apply the tuning panel's values every frame.
fn tuned(w: &mut World) {
    let gravity = ui::tune::number(w, "Gravity", 1800., 0.0..=4000.);
    let bounce = ui::tune::number(w, "Bounce", 0.35, 0.0..=1.0);
    let string = ui::tune::number(w, "String length", 140., 40.0..=260.);
    let blur = ui::tune::toggle(w, "Motion blur", true);
    let Some(scene) = w.resource::<Scene>().map(|s| (s.badge, s.blocks.clone())) else {
        return;
    };
    let (badge, blocks) = scene;
    for &b in &blocks {
        if w.get::<Gravity>(b).map(|g| g.0[1]) != Some(gravity) {
            w.insert(b, Gravity::down(gravity));
        }
        if let Some(body) = w.get::<Body>(b).copied() {
            if body.walls != Walls::Bounce(bounce) {
                w.insert(b, body.walls(Walls::Bounce(bounce)));
            }
        }
    }
    if let Some(mut tether) = w.get::<Tether>(badge).copied() {
        if tether.length != string {
            tether.length = string;
            w.insert(badge, tether);
        }
    }
    for e in blocks.iter().copied().chain([badge]) {
        match (blur, w.has::<MotionBlur>(e)) {
            (true, false) => w.insert(e, MotionBlur::new()),
            (false, true) => {
                w.remove::<MotionBlur>(e);
            }
            _ => {}
        }
    }
}

fn label(w: &mut World, parent: Entity, text: &str) {
    let t = ui::text(w, parent, text, Typography::Emphasis).unwrap();
    w.insert(t, Label::new(text).with_color(Color::rgb(0.25, 0.27, 0.32)));
}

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
            padding: 32.,
            gap: 40.,
            ..Layout::row()
        },
        Color::rgb(0.86, 0.87, 0.90),
    ));
    // Left: a badge on a string from a pin you can drag.
    let stage = w.spawn((Layout {
        width: Size::Px(320.),
        height: Size::Fill,
        ..Layout::column()
    },));
    set_parent(w, stage, root);
    label(w, stage, "Drag the pin");
    let pin = w.spawn((
        Layout {
            width: Size::Px(18.),
            height: Size::Px(18.),
            ..Layout::column()
        },
        Absolute {
            left: Some(151.),
            top: Some(60.),
            ..Absolute::default()
        },
        Radius(9.),
        Color::rgb(0.30, 0.32, 0.38),
        Elevation(4.),
        Draggable::new().lift(6.),
    ));
    set_parent(w, pin, stage);
    let badge = w.spawn((
        Layout {
            width: Size::Px(120.),
            height: Size::Px(80.),
            padding: 14.,
            ..Layout::column()
        },
        Absolute {
            left: Some(100.),
            top: Some(200.),
            ..Absolute::default()
        },
        Radius(16.),
        CornerSmoothing::CONTINUOUS,
        Color::rgb(0.98, 0.98, 0.99),
        Elevation(10.),
    ));
    set_parent(w, badge, stage);
    w.insert(badge, Draggable::new().lift(10.));
    w.insert(badge, Body::new().deceleration(0.999));
    w.insert(badge, Gravity::down(1400.));
    w.insert(
        badge,
        Tether::new(Anchor::Entity(pin), 140.)
            .spring(motion::Spring::new(0.5, 0.2))
            .rope(),
    );
    w.insert(badge, MotionBlur::new());
    label(w, badge, "On a string");
    // Right: a box blocks fall into.
    let tray = w.spawn((
        Layout {
            width: Size::Px(BOX[0]),
            height: Size::Px(BOX[1]),
            ..Layout::column()
        },
        Radius(24.),
        CornerSmoothing::CONTINUOUS,
        Color::rgb(0.93, 0.94, 0.96),
        Border {
            color: Color::rgb(0.80, 0.82, 0.86),
            width: 1.,
        },
    ));
    set_parent(w, tray, root);
    let inset = 12.;
    let max = [BOX[0] - BLOCK - inset, BOX[1] - BLOCK - inset];
    let colours = [
        Color::rgb(0.30, 0.45, 0.95),
        Color::rgb(0.95, 0.45, 0.30),
        Color::rgb(0.98, 0.70, 0.25),
        Color::rgb(0.30, 0.75, 0.55),
        Color::rgb(0.55, 0.45, 0.90),
    ];
    let mut blocks = Vec::new();
    for (i, colour) in colours.into_iter().enumerate() {
        let block = w.spawn((
            Layout {
                width: Size::Px(BLOCK),
                height: Size::Px(BLOCK),
                ..Layout::column()
            },
            Absolute {
                left: Some(0.),
                top: Some(0.),
                ..Absolute::default()
            },
            Radius(12.),
            colour,
            Elevation(4.),
            Draggable::new().lift(14.),
        ));
        w.insert(
            block,
            Body::new()
                .bounds([inset, inset], max)
                .walls(Walls::Bounce(0.35)),
        );
        w.insert(block, Gravity::down(1800.));
        w.insert(block, Collider::new().rect().restitution(0.3));
        w.insert(block, MotionBlur::new());
        set_parent(w, block, tray);
        // Two loose columns, dropped one above another, so they land in a pile.
        let column = (i % 2) as f32;
        motion::set(
            w,
            block,
            motion::Prop::X,
            140. + column * 64. + i as f32 * 4.,
        );
        motion::set(w, block, motion::Prop::Y, inset + (4 - i) as f32 * 40.);
        blocks.push(block);
    }
    ui::tune::TunePanel::mount(w, root, ui::UiId(90)).unwrap();
    w.insert_resource(Scene { pin, badge, blocks });
    tuned(w);
    app.add_system(Schedule::Update, tuned);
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
        app.update();
        let pin = app.world().resource::<Scene>().unwrap().pin;
        let mut exporter = rndr::Exporter::new()?;
        let (fw, fh) = (2 * W as u32, 2 * H as u32);
        let mut strip = Vec::new();
        let mut elapsed = 0u64;
        for at in [260u64, 600, 1100, 3500] {
            while elapsed < at {
                // Pull the pin aside early on, as a drag would.
                if elapsed == 160 {
                    motion::set(app.world_mut(), pin, motion::Prop::X, 70.);
                }
                clock.advance(Duration::from_millis(16));
                elapsed += 16;
                app.update();
            }
            let frame = rndr_paint::frame(&mut app);
            let image = exporter.render_frame(Some(app.world()), &frame, fw, fh, 2.)?;
            strip.extend_from_slice(&image.rgba);
        }
        let image = rndr::RgbaImage {
            width: fw,
            height: fh * 4,
            rgba: strip,
        };
        std::fs::write(
            args.get(i + 1).ok_or("capture path required")?,
            rndr::encode_png(&image)?,
        )?;
    } else {
        app.world_mut().insert_resource(WindowConfig {
            title: "RNDR — Forces".into(),
            size: LogicalSize::new(W, H),
            ..Default::default()
        });
        rndr::run(app);
    }
    Ok(())
}
