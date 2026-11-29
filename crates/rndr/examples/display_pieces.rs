//! Small display pieces from `rndr::ui`: badges in every tone, keyboard
//! shortcut chips and separators, on a glass card and a solid card.
//!
//! `--capture PATH` writes a 2x PNG.
use rndr::ui::{self, Badge, BadgeTone, Keybind, SurfaceAppearance, Token, Typography, UiId};
use rndr::*;

const W: f32 = 640.;
const H: f32 = 300.;
const TONES: [(&str, BadgeTone); 6] = [
    ("Draft", BadgeTone::Neutral),
    ("New", BadgeTone::Accent),
    ("Beta", BadgeTone::Info),
    ("Synced", BadgeTone::Success),
    ("3 pending", BadgeTone::Warning),
    ("Failed", BadgeTone::Danger),
];

fn row(w: &mut World, parent: Entity, gap: f32) -> Entity {
    let e = w.spawn((
        Layout {
            width: Size::Fill,
            gap,
            ..Layout::row()
        },
        Align {
            items: Items::Center,
            ..Default::default()
        },
    ));
    set_parent(w, e, parent);
    e
}

fn shortcut(w: &mut World, parent: Entity, id: u64, label: &str, keys: &[&str]) {
    let line = row(w, parent, 8.);
    let text = ui::text(w, line, label, Typography::Label).unwrap();
    w.get_mut::<Layout>(text).unwrap().width = Size::Fill;
    Keybind::mount(w, line, UiId(id), keys).unwrap();
}

fn card(w: &mut World, parent: Entity, key: u64, glass: bool) {
    let card = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            padding: 22.,
            gap: 14.,
            ..Layout::column()
        },
        Radius(24.),
        CornerSmoothing::CONTINUOUS,
    ));
    w.insert(
        card,
        if glass {
            SurfaceAppearance::glass(Material::glass().roughness(0.3), Token::Content)
        } else {
            SurfaceAppearance::Solid(Token::Content.into())
        },
    );
    set_parent(w, card, parent);
    let id = |n: u64| key * 100 + n;
    let badges = w.spawn((Layout {
        width: Size::Fill,
        gap: 8.,
        ..Layout::row()
    },));
    w.insert(badges, Wrap { line_gap: 8. });
    set_parent(w, badges, card);
    for (i, (text, tone)) in TONES.iter().enumerate() {
        Badge::mount(w, badges, UiId(id(i as u64)), text, *tone).unwrap();
    }
    ui::separator(w, card).unwrap();
    shortcut(w, card, id(11), "Search", &["⌘", "K"]);
    shortcut(w, card, id(12), "Command palette", &["⇧", "⌘", "P"]);
    shortcut(w, card, id(13), "Close tab", &["Ctrl", "W"]);
    let split = row(w, card, 12.);
    w.get_mut::<Layout>(split).unwrap().height = Size::Px(22.);
    ui::text(w, split, "Left", Typography::Secondary).unwrap();
    ui::vertical_separator(w, split).unwrap();
    ui::text(w, split, "Right", Typography::Secondary).unwrap();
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
    card(w, root, 1, true);
    card(w, root, 2, false);
    app
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let mut app = build();
    if let Some(i) = args.iter().position(|a| a == "--capture") {
        app.update();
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
            title: "RNDR — Display pieces".into(),
            size: LogicalSize::new(W, H),
            ..Default::default()
        });
        rndr::run(app);
    }
    Ok(())
}
