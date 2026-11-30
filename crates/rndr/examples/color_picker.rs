//! Colour picking: a `ColorPicker` panel with swatches, and a `ColorWell`
//! that opens one in a glass popover. Drag the square and hue strip, type a
//! hex code, or use the arrow keys. The preview tiles follow along.
//!
//! `--capture PATH` writes a 2x PNG; `--open` opens the well's popover first.
use rndr::ui::{
    self, ColorChanged, ColorPicker, ColorPickerProps, ColorWell, SurfaceAppearance, Token,
    Typography, UiId,
};
use rndr::*;

const W: f32 = 720.;
const H: f32 = 620.;

fn swatches() -> Vec<Color> {
    [
        (0.36, 0.55, 1.0),
        (0.62, 0.42, 0.98),
        (0.96, 0.42, 0.62),
        (1.0, 0.58, 0.28),
        (0.98, 0.80, 0.30),
        (0.30, 0.80, 0.55),
        (0.25, 0.75, 0.85),
    ]
    .into_iter()
    .map(|(r, g, b)| Color::rgb(r, g, b))
    .collect()
}

struct Screen {
    tile: Entity,
    accent: Entity,
    accent_well: Entity,
}

fn card(w: &mut World, parent: Entity, width: Size) -> Entity {
    let card = w.spawn((
        Layout {
            width,
            height: Size::Fill,
            padding: 20.,
            gap: 12.,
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

fn update(w: &mut World) {
    let (tile, accent, well) = {
        let s = w.resource::<Screen>().unwrap();
        (s.tile, s.accent, s.accent_well)
    };
    for change in events::<ColorChanged>(w).to_vec() {
        let target = if change.source == well { accent } else { tile };
        w.insert(target, change.color);
    }
}

fn build(open: bool) -> App {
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
    let start = Color::rgb(0.96, 0.42, 0.62);
    let left = card(w, root, Size::Hug);
    ui::text(w, left, "Brand colour", Typography::Heading).unwrap();
    ColorPicker::mount(
        w,
        left,
        UiId(1),
        ColorPickerProps::new("Brand colour").swatches(swatches()),
        start,
    )
    .unwrap();

    let right = card(w, root, Size::Fill);
    ui::text(w, right, "Theme", Typography::Heading).unwrap();
    let tile = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Px(120.),
            ..Layout::column()
        },
        Radius(18.),
        CornerSmoothing::CONTINUOUS,
        start,
    ));
    set_parent(w, tile, right);
    ui::text(w, right, "Accent", Typography::Secondary).unwrap();
    let accent_start = Color::rgb(0.36, 0.55, 1.0);
    let line = w.spawn((
        Layout {
            width: Size::Fill,
            gap: 16.,
            ..Layout::row()
        },
        Align {
            justify: Justify::Start,
            items: Items::Center,
        },
    ));
    set_parent(w, line, right);
    let well = ColorWell::mount(
        w,
        line,
        UiId(2),
        ColorPickerProps::new("Accent colour").swatches(swatches()),
        accent_start,
    )
    .unwrap();
    let accent = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Px(36.),
            ..Layout::column()
        },
        Radius(18.),
        accent_start,
    ));
    set_parent(w, accent, line);
    if open {
        well.popover.open(w, Some(well.picker.square)).unwrap();
    }
    w.insert_resource(Screen {
        tile,
        accent,
        accent_well: well.root,
    });
    app.add_system(Schedule::Update, update);
    app
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let open = args.iter().any(|a| a == "--open");
    let mut app = build(open);
    if let Some(i) = args.iter().position(|a| a == "--capture") {
        // Settle any opening motion on a manual clock.
        let clock = std::sync::Arc::new(ManualClock::new());
        app.set_clock(clock.clone());
        for _ in 0..40 {
            clock.advance(std::time::Duration::from_millis(16));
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
            title: "RNDR — Colour".into(),
            size: LogicalSize::new(W, H),
            ..Default::default()
        });
        rndr::run(app);
    }
    Ok(())
}
