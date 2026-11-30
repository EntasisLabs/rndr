//! Choreographed motion: an activity list that cascades in with
//! `motion::stagger_enter`, and a `RollingNumber` whose digits roll to each
//! new total, rightmost first. The list replays every few seconds.
//!
//! `--capture PATH` writes a 2x PNG strip of four moments mid-motion;
//! `--reduced` turns on reduced motion.
use rndr::motion::{self, Stagger, Transition};
use rndr::ui::{
    self, Badge, BadgeTone, RollingNumber, RollingNumberHandle, SurfaceAppearance, Token,
    Typography, UiId,
};
use rndr::*;
use std::time::Duration;

const W: f32 = 680.;
const H: f32 = 360.;
const TOTALS: [&str; 6] = [
    "$12,480", "$12,917", "$13,206", "$9,875", "$10,442", "$12,480",
];
const ACTIVITY: [(&str, Icon); 5] = [
    ("Invoice paid by Northwind", Icon::Check),
    ("New subscriber in Lisbon", Icon::Users),
    ("Payout scheduled", Icon::Folder),
    ("Refund issued", Icon::Info),
    ("Plan upgraded to Team", Icon::House),
];

struct Screen {
    total_parent: Entity,
    list: Entity,
    rows: Vec<Entity>,
    tick: u64,
    replay: u64,
}

fn card(w: &mut World, parent: Entity, width: Size) -> Entity {
    let card = w.spawn((
        Layout {
            width,
            height: Size::Fill,
            padding: 22.,
            gap: 10.,
            ..Layout::column()
        },
        Radius(24.),
        CornerSmoothing::CONTINUOUS,
    ));
    w.insert(
        card,
        SurfaceAppearance::glass(Material::glass().roughness(0.3), Token::Content),
    );
    set_parent(w, card, parent);
    card
}

fn mount_total(w: &mut World, parent: Entity, text: &str) -> RollingNumberHandle {
    let h = RollingNumber::mount(w, parent, UiId(10), text, Typography::Title).unwrap();
    let mut style = ui::UiTheme::default().typography(Typography::Title);
    style.size = 44.;
    style.weight = 700;
    h.set_style(w, Some(style)).unwrap();
    h
}

/// Spawn the activity rows and cascade them in.
fn cascade(w: &mut World, list: Entity) -> Vec<Entity> {
    let rows: Vec<Entity> = ACTIVITY
        .iter()
        .map(|(text, icon)| {
            let row = w.spawn((
                Layout {
                    width: Size::Fill,
                    height: Size::Px(36.),
                    gap: 10.,
                    ..Layout::row()
                },
                Align {
                    justify: Justify::Start,
                    items: Items::Center,
                },
            ));
            set_parent(w, row, list);
            let glyph = ui::text(w, row, &icon.scalar().to_string(), Typography::Label).unwrap();
            w.get_mut::<Layout>(glyph).unwrap().width = Size::Px(18.);
            ui::text(w, row, text, Typography::Label).unwrap();
            row
        })
        .collect();
    motion::stagger_enter(
        w,
        &rows,
        Transition::slide(0., 14.),
        Stagger::new(0.07).max_total(0.4),
    );
    rows
}

fn update(w: &mut World) {
    let now = w.resource::<Time>().map_or(Duration::ZERO, |t| t.now);
    let tick = now.as_millis() as u64 / 1600;
    let replay = now.as_millis() as u64 / 6000;
    let (parent, tick_changed, replay_changed, list, old) = {
        let s = w.resource_mut::<Screen>().unwrap();
        let tick_changed = tick != s.tick;
        let replay_changed = replay != s.replay;
        s.tick = tick;
        s.replay = replay;
        let old = if replay_changed {
            std::mem::take(&mut s.rows)
        } else {
            Vec::new()
        };
        (s.total_parent, tick_changed, replay_changed, s.list, old)
    };
    if tick_changed {
        mount_total(w, parent, TOTALS[tick as usize % TOTALS.len()]);
    }
    if replay_changed {
        for row in old {
            despawn(w, row);
        }
        let rows = cascade(w, list);
        w.resource_mut::<Screen>().unwrap().rows = rows;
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
            padding: 24.,
            gap: 24.,
            ..Layout::row()
        },
        Gradient::Linear {
            angle: -0.9,
            stops: vec![
                GradientStop::new(0., Color::rgb(0.13, 0.20, 0.30)),
                GradientStop::new(0.5, Color::rgb(0.22, 0.42, 0.50)),
                GradientStop::new(1., Color::rgb(0.45, 0.33, 0.50)),
            ],
        },
        Color::rgb(0.2, 0.36, 0.45),
    ));
    let left = card(w, root, Size::Px(270.));
    ui::text(w, left, "Revenue this month", Typography::Secondary).unwrap();
    mount_total(w, left, TOTALS[0]);
    Badge::mount(w, left, UiId(11), "+4.2% vs last month", BadgeTone::Success).unwrap();
    let right = card(w, root, Size::Fill);
    ui::text(w, right, "Activity", Typography::Heading).unwrap();
    let list = w.spawn((Layout {
        width: Size::Fill,
        gap: 4.,
        ..Layout::column()
    },));
    set_parent(w, list, right);
    let rows = cascade(w, list);
    w.insert_resource(Screen {
        total_parent: left,
        list,
        rows,
        tick: 0,
        replay: 0,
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
        // Roll the total now so the strip catches digits mid-roll.
        let parent = app.world().resource::<Screen>().unwrap().total_parent;
        mount_total(app.world_mut(), parent, "$13,206");
        let mut exporter = rndr::Exporter::new()?;
        let (fw, fh) = (2 * W as u32, 2 * H as u32);
        let mut strip = Vec::with_capacity((fw * fh * 4 * 4) as usize);
        let mut elapsed = 0;
        for at in [90u64, 200, 360, 1200] {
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
            height: fh * 4,
            rgba: strip,
        };
        std::fs::write(
            args.get(i + 1).ok_or("capture path required")?,
            rndr::encode_png(&image)?,
        )?;
    } else {
        app.world_mut().insert_resource(WindowConfig {
            title: "RNDR — Motion".into(),
            size: LogicalSize::new(W, H),
            ..Default::default()
        });
        rndr::run(app);
    }
    Ok(())
}
