//! Transitions: a blur-replace crossfade between two cards, a dissolve, and
//! a corner morph from square to circle. They replay every few seconds.
//!
//! `--capture PATH` writes a 2x PNG strip of four moments mid-transition;
//! `--reduced` turns on reduced motion.
use rndr::motion::{self, Curve, Easing, Prop, Transition};
use rndr::ui::{self, SurfaceAppearance, Token, Typography};
use rndr::*;
use std::time::Duration;

const W: f32 = 760.;
const H: f32 = 260.;

struct Screen {
    blur_slot: Entity,
    blur_card: Entity,
    flip: bool,
    dissolve_slot: Entity,
    dissolve_card: Option<Entity>,
    morph: Entity,
    round: bool,
    cycle: u64,
}

fn card(w: &mut World, parent: Entity, title: &str, tint: Color) -> Entity {
    let c = w.spawn((
        Layout {
            width: Size::Px(200.),
            height: Size::Px(150.),
            padding: 18.,
            ..Layout::column()
        },
        Radius(20.),
        CornerSmoothing::CONTINUOUS,
        tint,
    ));
    w.insert(
        c,
        SurfaceAppearance::glass(Material::glass().roughness(0.25), Token::Content),
    );
    set_parent(w, c, parent);
    ui::text(w, c, title, Typography::Heading).unwrap();
    ui::text(w, c, "Transitions keep their place.", Typography::Secondary).unwrap();
    c
}

fn slot(w: &mut World, parent: Entity, label: &str) -> Entity {
    let column = w.spawn((Layout {
        width: Size::Px(200.),
        height: Size::Fill,
        gap: 10.,
        ..Layout::column()
    },));
    set_parent(w, column, parent);
    ui::text(w, column, label, Typography::Overline).unwrap();
    let s = w.spawn((Layout {
        width: Size::Px(200.),
        height: Size::Px(150.),
        ..Layout::column()
    },));
    set_parent(w, s, column);
    s
}

fn anim() -> motion::Anim {
    Curve::tween(0.6, Easing::EaseInOut).into()
}

/// Run each demo once more.
fn play(w: &mut World) {
    let (blur_slot, old, flip, dslot, dcard, morph, round) = {
        let s = w.resource::<Screen>().unwrap();
        (
            s.blur_slot,
            s.blur_card,
            s.flip,
            s.dissolve_slot,
            s.dissolve_card,
            s.morph,
            s.round,
        )
    };
    // Blur-replace: the old card blurs away over the new one.
    let (title, tint) = if flip {
        ("Chat", Color::rgba(0.3, 0.5, 0.9, 0.25))
    } else {
        ("Work", Color::rgba(0.8, 0.4, 0.6, 0.25))
    };
    let new = card(w, blur_slot, title, tint);
    motion::replace(w, old, new, Transition::blur(14.).with_anim(anim()));
    // Dissolve: break the card up, or bring it back whole.
    let dissolve_card = match dcard {
        Some(c) => {
            motion::exit(w, c, Transition::dissolve().with_anim(anim()));
            None
        }
        None => {
            let c = card(w, dslot, "Dissolve", Color::rgba(0.3, 0.8, 0.6, 0.25));
            motion::enter(w, c, Transition::dissolve().with_anim(anim()));
            Some(c)
        }
    };
    // Morph: square to circle and back.
    motion::animate(
        w,
        morph,
        Prop::Radius,
        if round { 12. } else { 75. },
        anim(),
    );
    let s = w.resource_mut::<Screen>().unwrap();
    s.blur_card = new;
    s.flip = !flip;
    s.dissolve_card = dissolve_card;
    s.round = !round;
}

fn update(w: &mut World) {
    let now = w.resource::<Time>().map_or(Duration::ZERO, |t| t.now);
    let cycle = now.as_millis() as u64 / 2500;
    if cycle != w.resource::<Screen>().unwrap().cycle {
        w.resource_mut::<Screen>().unwrap().cycle = cycle;
        play(w);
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
    let root = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            padding: 28.,
            gap: 44.,
            ..Layout::row()
        },
        Gradient::Linear {
            angle: -0.9,
            stops: vec![
                GradientStop::new(0., Color::rgb(0.11, 0.17, 0.27)),
                GradientStop::new(0.5, Color::rgb(0.20, 0.36, 0.44)),
                GradientStop::new(1., Color::rgb(0.38, 0.27, 0.44)),
            ],
        },
        Color::rgb(0.18, 0.3, 0.4),
    ));
    let blur_slot = slot(w, root, "Blur replace");
    let blur_card = card(w, blur_slot, "Chat", Color::rgba(0.3, 0.5, 0.9, 0.25));
    let dissolve_slot = slot(w, root, "Dissolve");
    let dissolve_card = card(
        w,
        dissolve_slot,
        "Dissolve",
        Color::rgba(0.3, 0.8, 0.6, 0.25),
    );
    let morph_slot = slot(w, root, "Corner morph");
    let morph = w.spawn((
        Layout {
            width: Size::Px(150.),
            height: Size::Px(150.),
            ..Layout::column()
        },
        Radius(12.),
        Color::rgb(0.95, 0.72, 0.45),
    ));
    set_parent(w, morph, morph_slot);
    w.insert_resource(Screen {
        blur_slot,
        blur_card,
        flip: false,
        dissolve_slot,
        dissolve_card: Some(dissolve_card),
        morph,
        round: false,
        cycle: 0,
    });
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
        for _ in 0..3 {
            app.update();
        }
        play(app.world_mut());
        let mut exporter = rndr::Exporter::new()?;
        let (fw, fh) = (2 * W as u32, 2 * H as u32);
        let mut strip = Vec::new();
        let mut elapsed = 0;
        for at in [0u64, 200, 380, 800] {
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
            height: fh * 4,
            rgba: strip,
        };
        std::fs::write(
            args.get(i + 1).ok_or("capture path required")?,
            rndr::encode_png(&image)?,
        )?;
    } else {
        app.world_mut().insert_resource(WindowConfig {
            title: "RNDR — Transitions".into(),
            size: LogicalSize::new(W, H),
            ..Default::default()
        });
        rndr::run(app);
    }
    Ok(())
}
