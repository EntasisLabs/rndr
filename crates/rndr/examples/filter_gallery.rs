//! Composable image filters: the same card through each `Filter`, a
//! duotone-then-halftone chain, and a panel whose `BackdropFilters` turn the
//! content behind it into a CRT.
//!
//! `--capture PATH` writes a 2x PNG.
use rndr::ui::{self, Typography};
use rndr::*;

const W: f32 = 900.;
const H: f32 = 640.;

/// A small scene with tones, edges and type for a filter to work on.
fn card(w: &mut World, parent: Entity, label: &str, filters: Vec<Filter>) {
    let cell = w.spawn((Layout {
        width: Size::Px(156.),
        gap: 6.,
        ..Layout::column()
    },));
    set_parent(w, cell, parent);
    let art = w.spawn((
        Layout {
            width: Size::Px(156.),
            height: Size::Px(112.),
            padding: 14.,
            ..Layout::column()
        },
        Radius(16.),
        CornerSmoothing::CONTINUOUS,
        Color::rgb(0.2, 0.3, 0.5),
        Gradient::Linear {
            angle: -0.6,
            stops: vec![
                GradientStop::new(0., Color::rgb(0.10, 0.16, 0.36)),
                GradientStop::new(0.55, Color::rgb(0.86, 0.36, 0.48)),
                GradientStop::new(1., Color::rgb(1.0, 0.82, 0.46)),
            ],
        },
    ));
    set_parent(w, art, cell);
    let sun = w.spawn((
        Layout {
            width: Size::Px(46.),
            height: Size::Px(46.),
            ..Layout::column()
        },
        Absolute {
            right: Some(16.),
            top: Some(14.),
            ..Absolute::default()
        },
        Radius(23.),
        Color::rgb(1.0, 0.94, 0.78),
    ));
    set_parent(w, sun, art);
    let word = ui::text(w, art, "Aa", Typography::Title).unwrap();
    w.insert(
        word,
        TextStyle {
            size: 40.,
            weight: 800,
            ..Default::default()
        },
    );
    if !filters.is_empty() {
        w.insert(art, Filters::new(filters));
    }
    ui::text(w, cell, label, Typography::Secondary).unwrap();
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
            gap: 18.,
            ..Layout::column()
        },
        Color::rgb(0.07, 0.08, 0.10),
    ));
    let navy = Color::rgb(0.10, 0.12, 0.32);
    let peach = Color::rgb(1.0, 0.80, 0.62);
    let rows: [Vec<(&str, Vec<Filter>)>; 2] = [
        vec![
            ("Original", vec![]),
            ("Duotone", vec![Filter::duotone(navy, peach)]),
            (
                "Halftone",
                vec![Filter::Halftone {
                    cell: 6.,
                    angle: 0.785,
                    paper: Some(Color::rgb(0.97, 0.95, 0.90)),
                }],
            ),
            (
                "Duotone → halftone",
                vec![
                    Filter::duotone(navy, peach),
                    Filter::Halftone {
                        cell: 5.,
                        angle: 0.785,
                        paper: Some(Color::rgb(0.98, 0.94, 0.88)),
                    },
                ],
            ),
            ("Bayer dither", vec![Filter::dither(2)]),
        ],
        vec![
            ("Pixelate", vec![Filter::pixelate(8.)]),
            ("CRT scanlines", vec![Filter::scanlines(3.)]),
            (
                "Chromatic aberration",
                vec![Filter::chromatic_aberration(4.)],
            ),
            ("Grayscale", vec![Filter::grayscale()]),
            ("Tint", vec![Filter::tint(Color::rgb(0.3, 0.8, 0.7))]),
        ],
    ];
    for row in rows {
        let line = w.spawn((Layout {
            width: Size::Fill,
            gap: 16.,
            ..Layout::row()
        },));
        set_parent(w, line, root);
        for (label, filters) in row {
            card(w, line, label, filters);
        }
    }
    // A live scene with a CRT panel over half of it.
    let stage = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            padding: 18.,
            ..Layout::row()
        },
        Radius(18.),
        Color::rgb(0.2, 0.3, 0.5),
        Gradient::Linear {
            angle: -1.2,
            stops: vec![
                GradientStop::new(0., Color::rgb(0.18, 0.55, 0.62)),
                GradientStop::new(0.5, Color::rgb(0.40, 0.30, 0.70)),
                GradientStop::new(1., Color::rgb(0.95, 0.45, 0.40)),
            ],
        },
    ));
    set_parent(w, stage, root);
    let headline = ui::text(w, stage, "Backdrop filters", Typography::Title).unwrap();
    w.insert(
        headline,
        TextStyle {
            size: 44.,
            weight: 800,
            ..Default::default()
        },
    );
    let panel = w.spawn((
        Layout {
            width: Size::Px(560.),
            height: Size::Fill,
            ..Layout::column()
        },
        Absolute {
            right: Some(18.),
            top: Some(14.),
            bottom: Some(14.),
            ..Absolute::default()
        },
        Radius(14.),
        CornerSmoothing::CONTINUOUS,
        Border {
            color: Color::rgba(1.0, 1.0, 1.0, 0.35),
            width: 1.,
        },
        BackdropFilters::new([Filter::chromatic_aberration(3.), Filter::scanlines(3.)]),
    ));
    set_parent(w, panel, stage);
    app
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let mut app = build();
    if let Some(i) = args.iter().position(|a| a == "--capture") {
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
            title: "RNDR — Filters".into(),
            size: LogicalSize::new(W, H),
            ..Default::default()
        });
        rndr::run(app);
    }
    Ok(())
}
