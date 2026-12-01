//! Sequenced motion under the scene light. Three cards lift one after
//! another in a wave, each settling as the next rises (`motion::sequence`),
//! then a badge pops onto the last. Click a card to replay. Drag the puck
//! and let go: it springs home at the speed you threw it
//! (`motion::VelocityTracker`).
//!
//! `--capture PATH` writes a 2x PNG strip of five moments in the wave;
//! `--reduced` turns on reduced motion.
use rndr::light::Elevation;
use rndr::motion::{self, Anim, Curve, Easing, Prop, Sequence, Step, Transition, VelocityTracker};
use rndr::ui::{self, Typography};
use rndr::*;
use std::time::Duration;

const W: f32 = 760.;
const H: f32 = 300.;
const REST: f32 = 3.;
const LIFT: f32 = 26.;

struct Scene {
    cards: Vec<Entity>,
    badge: Entity,
    puck: Entity,
    held: Option<[f32; 2]>,
    tracker: VelocityTracker,
}

fn lift() -> Anim {
    Curve::spring(0.4, 0.15).into()
}

fn height() -> Anim {
    Curve::tween(0.3, Easing::EaseOut).into()
}

/// Lift card `i`, settling card `i - 1` at the same time.
fn wave(cards: &[Entity], badge: Entity) -> Sequence {
    let mut seq = Sequence::new();
    for (i, &card) in cards.iter().enumerate() {
        seq = seq
            .then(Step::animate(card, Prop::Y, -16., lift()))
            .with(Step::animate(card, Prop::Elevation, LIFT, height()));
        if i > 0 {
            let before = cards[i - 1];
            seq = seq
                .with(Step::animate(before, Prop::Y, 0., lift()))
                .with(Step::animate(before, Prop::Elevation, REST, height()));
        }
    }
    let last = *cards.last().expect("cards");
    seq.then(Step::animate(last, Prop::Y, 0., lift()))
        .with(Step::animate(last, Prop::Elevation, REST, height()))
        .with(Step::enter(
            badge,
            Transition::scale(0.4).with_anim(Curve::spring(0.35, 0.35).into()),
        ))
}

fn card(w: &mut World, parent: Entity, label: &str) -> Entity {
    let c = w.spawn((
        Layout {
            width: Size::Px(140.),
            height: Size::Px(140.),
            padding: 16.,
            ..Layout::column()
        },
        Radius(20.),
        CornerSmoothing::CONTINUOUS,
        Color::rgb(0.98, 0.98, 0.99),
        Elevation(REST),
    ));
    set_parent(w, c, parent);
    let t = ui::text(w, c, label, Typography::Emphasis).unwrap();
    w.insert(
        t,
        Label::new(label).with_color(Color::rgb(0.25, 0.27, 0.32)),
    );
    c
}

fn update(w: &mut World) {
    let Some(input) = w.resource::<Input>().map(|i| i.pointer) else {
        return;
    };
    let now = w.resource::<Time>().map_or(Duration::ZERO, |t| t.now);
    let (cards, badge, puck, held) = {
        let s = w.resource::<Scene>().unwrap();
        (s.cards.clone(), s.badge, s.puck, s.held)
    };
    let at = input.position;
    let over = |w: &World, e: Entity| w.get::<Rect>(e).is_some_and(|r| r.contains(at[0], at[1]));
    if input.pressed && over(w, puck) {
        // Grab the puck where it is drawn, offset included.
        let x = motion::value(w, puck, Prop::X).unwrap_or(0.);
        let y = motion::value(w, puck, Prop::Y).unwrap_or(0.);
        let s = w.resource_mut::<Scene>().unwrap();
        s.held = Some([at[0] - x, at[1] - y]);
        s.tracker.reset();
        motion::animate(w, puck, Prop::Elevation, 30., height());
    } else if input.pressed && cards.iter().any(|&c| over(w, c)) {
        motion::set(w, badge, Prop::Opacity, 0.);
        motion::sequence(w, wave(&cards, badge));
    }
    if let Some(grab) = held {
        let offset = [at[0] - grab[0], at[1] - grab[1]];
        if input.down {
            motion::set(w, puck, Prop::X, offset[0]);
            motion::set(w, puck, Prop::Y, offset[1]);
            w.resource_mut::<Scene>()
                .unwrap()
                .tracker
                .record(now, offset);
        }
        if input.released || !input.down {
            let [vx, vy] = w.resource::<Scene>().unwrap().tracker.velocity();
            let home = Curve::spring(0.6, 0.3);
            motion::animate(w, puck, Prop::X, 0., Anim::new(home).velocity(vx));
            motion::animate(w, puck, Prop::Y, 0., Anim::new(home).velocity(vy));
            motion::animate(w, puck, Prop::Elevation, 6., height());
            w.resource_mut::<Scene>().unwrap().held = None;
        }
    }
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
            padding: 48.,
            gap: 32.,
            ..Layout::row()
        },
        Align {
            items: Items::Center,
            ..Align::default()
        },
        Color::rgb(0.86, 0.87, 0.90),
    ));
    let cards: Vec<Entity> = ["One", "Two", "Three"]
        .iter()
        .map(|l| card(w, root, l))
        .collect();
    let badge = w.spawn((
        Layout {
            width: Size::Px(22.),
            height: Size::Px(22.),
            ..Layout::column()
        },
        Absolute {
            right: Some(14.),
            top: Some(14.),
            ..Absolute::default()
        },
        Radius(11.),
        Color::rgb(1.0, 0.35, 0.55),
        Opacity(0.),
    ));
    set_parent(w, badge, cards[2]);
    let pad = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Px(140.),
            ..Layout::column()
        },
        Align::center(),
    ));
    set_parent(w, pad, root);
    let puck = w.spawn((
        Layout {
            width: Size::Px(72.),
            height: Size::Px(72.),
            ..Layout::column()
        },
        Radius(36.),
        Color::rgb(0.30, 0.45, 0.95),
        Elevation(6.),
    ));
    set_parent(w, puck, pad);
    w.insert_resource(Scene {
        cards: cards.clone(),
        badge,
        puck,
        held: None,
        tracker: VelocityTracker::new(),
    });
    motion::sequence(w, wave(&cards, badge));
    app.add_system(Schedule::Update, update);
    app
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let mut app = build();
    if args.iter().any(|a| a == "--reduced") {
        app.world_mut().insert_resource(motion::MotionSettings {
            reduced_motion: true,
            ..Default::default()
        });
    }
    if let Some(i) = args.iter().position(|a| a == "--capture") {
        let clock = std::sync::Arc::new(ManualClock::new());
        app.set_clock(clock.clone());
        app.world_mut()
            .resource_mut::<Input>()
            .unwrap()
            .pointer
            .position = [-100., -100.];
        let mut exporter = rndr::Exporter::new()?;
        let (fw, fh) = (2 * W as u32, 2 * H as u32);
        let moments = [150u64, 750, 1500, 2300, 3200];
        let mut strip = Vec::with_capacity((fw * fh * 4) as usize * moments.len());
        let mut elapsed = 0;
        app.update();
        for at in moments {
            while elapsed < at {
                let step = (at - elapsed).min(16);
                clock.advance(Duration::from_millis(step));
                elapsed += step;
                app.update();
            }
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
            title: "RNDR — Motion sequence".into(),
            size: LogicalSize::new(W, H),
            ..Default::default()
        });
        rndr::run(app);
    }
    Ok(())
}
