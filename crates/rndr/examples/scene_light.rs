//! Scene light: cards at increasing `Elevation` cast shadows away from one
//! light, longer and softer the higher they sit; a glass card uses the same
//! height, and picks up the colour of the glowing orb beside it. Click to
//! move the light; cards lift on hover.
//!
//! `--capture PATH` writes a 2x PNG with the default light; `--light X,Y`
//! sets the light's direction first (e.g. `--light 0.5,-0.6`).
use rndr::light::Elevation;
use rndr::motion::{self, Curve, Easing, Prop};
use rndr::ui::{self, SurfaceAppearance, Token, Typography};
use rndr::*;

const W: f32 = 1120.;
const H: f32 = 360.;
const HEIGHTS: [f32; 4] = [2., 8., 20., 40.];

struct Cards(Vec<(Entity, f32)>);

fn card(w: &mut World, parent: Entity, label: &str, height: f32) -> Entity {
    let c = w.spawn((
        Layout {
            width: Size::Px(150.),
            height: Size::Px(150.),
            padding: 16.,
            ..Layout::column()
        },
        Radius(18.),
        CornerSmoothing::CONTINUOUS,
        Color::rgb(0.98, 0.98, 0.99),
        Elevation(height),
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
    // Lift the hovered card; settle the rest at their resting height.
    let at = w
        .resource::<Input>()
        .map(|i| i.pointer.position)
        .unwrap_or_default();
    let cards = w
        .resource::<Cards>()
        .map(|c| c.0.clone())
        .unwrap_or_default();
    for (e, rest) in cards {
        let over = w.get::<Rect>(e).is_some_and(|r| r.contains(at[0], at[1]));
        let target = if over { rest + 16. } else { rest };
        if motion::target(w, e, Prop::Elevation) != Some(target) {
            motion::animate(
                w,
                e,
                Prop::Elevation,
                target,
                Curve::tween(0.25, Easing::EaseOut),
            );
        }
    }
    // Click moves the light to come from the pointer's side.
    let clicked = w.resource::<Input>().is_some_and(|i| i.pointer.pressed);
    if clicked {
        let x = (at[0] / W - 0.5) * -1.2;
        let y = (at[1] / H - 0.5) * -1.2;
        w.insert_resource(LightEnvironment {
            direction: [-x, -y, -1.],
            exposure: 1.,
        });
    }
}

fn build(light: Option<[f32; 2]>) -> App {
    let mut app = App::new();
    app.add_plugin(ui::UiPlugin);
    let w = app.world_mut();
    w.insert_resource(Viewport::new(W, H));
    #[cfg(feature = "parley")]
    w.insert_resource::<std::sync::Arc<dyn TextEngine>>(std::sync::Arc::new(ParleyText::bundled()));
    if let Some([x, y]) = light {
        w.insert_resource(LightEnvironment {
            direction: [x, y, -1.],
            exposure: 1.,
        });
    }
    let root = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            padding: 40.,
            gap: 40.,
            ..Layout::row()
        },
        Color::rgb(0.86, 0.87, 0.90),
    ));
    let mut cards = Vec::new();
    for h in HEIGHTS {
        let c = card(w, root, &format!("{h} pt"), h);
        cards.push((c, h));
    }
    let glass = w.spawn((
        Layout {
            width: Size::Px(150.),
            height: Size::Px(150.),
            padding: 16.,
            ..Layout::column()
        },
        Radius(18.),
        CornerSmoothing::CONTINUOUS,
        Elevation(20.),
    ));
    w.insert(
        glass,
        SurfaceAppearance::glass(Material::glass().roughness(0.2), Token::Content),
    );
    set_parent(w, glass, root);
    ui::text(w, glass, "Glass 20 pt", Typography::Emphasis).unwrap();
    cards.push((glass, 20.));
    // A glowing orb lights the glass beside it in its own colour.
    let orb = w.spawn((
        Layout {
            width: Size::Px(44.),
            height: Size::Px(44.),
            ..Layout::column()
        },
        Radius(22.),
        Color::rgb(1.0, 0.35, 0.75),
        rndr::fx::Glow::new(Color::rgb(1.0, 0.3, 0.75))
            .radius(24.)
            .intensity(0.9),
        rndr::light::Emissive::new(Color::rgb(1.0, 0.25, 0.7))
            .intensity(1.6)
            .radius(160.),
    ));
    set_parent(w, orb, root);
    w.insert_resource(Cards(cards));
    app.add_system(Schedule::Update, update);
    app
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let light = args
        .iter()
        .position(|a| a == "--light")
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.split_once(','))
        .and_then(|(x, y)| Some([x.parse().ok()?, y.parse().ok()?]));
    let mut app = build(light);
    if let Some(i) = args.iter().position(|a| a == "--capture") {
        app.world_mut()
            .resource_mut::<Input>()
            .unwrap()
            .pointer
            .position = [-100., -100.];
        for _ in 0..3 {
            app.update();
        }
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
            title: "RNDR — Scene light".into(),
            size: LogicalSize::new(W, H),
            ..Default::default()
        });
        rndr::run(app);
    }
    Ok(())
}
