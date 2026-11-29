//! Reference composition for declarative glass: a sidebar, a segmented
//! control and a composer, with lighter glass nested inside glass, over a
//! smooth wave backdrop. `--capture PATH` writes a 2x PNG.
use rndr::*;
use rndr_paint::{Canvas, CanvasPainter, CanvasRegistry, FillRule, Path};

const W: f32 = 740.;
const H: f32 = 400.;
const INK: Color = Color::rgb(0.95, 0.97, 1.0);
const MUTED: Color = Color::rgba(0.88, 0.92, 0.97, 0.72);

fn at(x: f32, y: f32) -> Absolute {
    Absolute {
        left: Some(x),
        top: Some(y),
        ..Default::default()
    }
}
fn sized(w: f32, h: f32) -> Layout {
    Layout {
        width: Size::Px(w),
        height: Size::Px(h),
        ..Layout::row()
    }
}
fn text(size: f32, weight: u16) -> TextStyle {
    TextStyle {
        size,
        weight,
        ..Default::default()
    }
}

/// Broad, low-contrast wave bands like a desktop wallpaper.
struct Waves;
impl CanvasPainter for Waves {
    fn paint(&self, _: &World, c: &mut Canvas) {
        let band = |c: &mut Canvas, y0: f32, amp: f32, phase: f32, color: Color| {
            let mut p = Path::builder();
            p.move_to([-20., H + 20.]).line_to([-20., y0]);
            let steps = 8;
            for i in 0..steps {
                let x0 = -20. + (W + 40.) * i as f32 / steps as f32;
                let x1 = -20. + (W + 40.) * (i + 1) as f32 / steps as f32;
                let y = |x: f32| y0 + amp * ((x / W) * std::f32::consts::TAU + phase).sin();
                let xm = (x0 + x1) * 0.5;
                p.quad_to([xm, 2. * y(xm) - 0.5 * (y(x0) + y(x1))], [x1, y(x1)]);
            }
            p.line_to([W + 20., H + 20.]).close();
            c.fill(p.build(), color, FillRule::NonZero);
        };
        band(c, 60., 70., 0.6, Color::rgba(0.20, 0.45, 0.55, 0.35));
        band(c, 190., 55., 2.4, Color::rgba(0.12, 0.22, 0.38, 0.30));
        band(c, 260., 45., 4.1, Color::rgba(0.42, 0.30, 0.52, 0.30));
        let mut sweep = Path::builder();
        sweep
            .move_to([430., -20.])
            .cubic_to([560., 120.], [480., 260.], [760., 300.])
            .line_to([760., -20.])
            .close();
        c.fill(
            sweep.build(),
            Color::rgba(0.55, 0.70, 0.80, 0.16),
            FillRule::NonZero,
        );
    }
}

fn glass(w: &mut World, parent: Entity, rect: [f32; 4], radius: f32, material: Material) -> Entity {
    let e = w.spawn((
        sized(rect[2], rect[3]),
        at(rect[0], rect[1]),
        Radius(radius),
        material,
    ));
    set_parent(w, e, parent);
    e
}
fn label(
    w: &mut World,
    parent: Entity,
    x: f32,
    y: f32,
    value: &str,
    style: TextStyle,
    color: Color,
) {
    let e = w.spawn((
        sized(420., style.size * 2.),
        at(x, y),
        Label::new(value).with_color(color),
        style,
    ));
    set_parent(w, e, parent);
}
fn bar(w: &mut World, parent: Entity, x: f32, y: f32, width: f32) {
    let e = w.spawn((
        sized(width, 11.),
        at(x, y),
        Radius(5.5),
        Color::rgba(0.85, 0.90, 0.96, 0.22),
    ));
    set_parent(w, e, parent);
}

fn panel() -> Material {
    Material::glass().roughness(0.3)
}
fn pill() -> Material {
    Material::glass().thickness(4.).bevel(10.).roughness(0.2)
}

fn build() -> App {
    let mut app = App::new();
    let w = app.world_mut();
    w.insert_resource(Viewport::new(W, H));
    #[cfg(feature = "parley")]
    w.insert_resource::<std::sync::Arc<dyn TextEngine>>(std::sync::Arc::new(
        rndr::ParleyText::bundled(),
    ));
    let mut registry = CanvasRegistry::new();
    registry.insert(1, Waves);
    w.insert_resource(registry);
    let root = w.spawn((
        sized(W, H),
        Color::rgb(0.2, 0.36, 0.45),
        Gradient::Linear {
            angle: -0.9,
            stops: vec![
                GradientStop {
                    offset: 0.,
                    color: Color::rgb(0.13, 0.20, 0.30),
                },
                GradientStop {
                    offset: 0.45,
                    color: Color::rgb(0.22, 0.42, 0.50),
                },
                GradientStop {
                    offset: 1.,
                    color: Color::rgb(0.45, 0.33, 0.50),
                },
            ],
        },
    ));
    let waves = w.spawn((sized(W, H), at(0., 0.), SurfaceSlot { id: 1 }));
    set_parent(w, waves, root);

    let sidebar = glass(w, root, [20., 21., 188., 362.], 36., panel());
    label(w, sidebar, 30., 30., "Workspace", text(16., 700), INK);
    glass(w, sidebar, [16., 80., 156., 41.], 20.5, pill());
    for (i, item) in ["Home", "Agents", "Projects", "Memory"]
        .into_iter()
        .enumerate()
    {
        label(
            w,
            sidebar,
            44.,
            90. + i as f32 * 49.,
            item,
            text(16., 400),
            INK,
        );
    }
    label(w, sidebar, 44., 310., "Settings", text(16., 400), INK);

    let tabs = glass(w, root, [390., 23., 324., 57.], 28.5, panel());
    glass(w, tabs, [7., 7., 108., 43.], 21.5, pill());
    for (x, item) in [(38., "Chat"), (142., "Work"), (237., "Explore")] {
        label(w, tabs, x, 17., item, text(16., 400), INK);
    }

    label(w, root, 247., 84., "Your continuum.", text(32., 700), INK);
    label(
        w,
        root,
        247.,
        135.,
        "What would you like to work on?",
        text(16., 400),
        MUTED,
    );
    bar(w, root, 245., 181., 423.);
    bar(w, root, 245., 215., 370.);
    bar(w, root, 245., 250., 318.);

    let composer = glass(w, root, [235., 300., 481., 83.], 40., panel());
    label(
        w,
        composer,
        28.,
        30.,
        "Message Medousa…",
        text(16., 400),
        MUTED,
    );
    glass(w, composer, [418., 18., 46., 46.], 23., pill());
    app
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let mut app = build();
    if args.iter().any(|a| a == "--right-light") {
        app.world_mut().insert_resource(LightEnvironment {
            direction: [0.6, -0.5, -0.8],
            exposure: 1.,
        });
    }
    if let Some(i) = args.iter().position(|a| a == "--capture") {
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
            title: "RNDR — Glass reference".into(),
            size: LogicalSize::new(W, H),
            ..Default::default()
        });
        rndr::run(app);
    }
    Ok(())
}
