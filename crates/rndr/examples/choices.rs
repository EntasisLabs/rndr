//! `RadioGroup` and `Accordion` from `rndr::ui` on a glass card. The host
//! accepts each radio request by re-mounting with the new value.
//!
//! `--capture PATH` writes a 2x PNG after picking "Dark" and opening the
//! second section.
use rndr::ui::{
    self,
    selection::{OptionId, SelectOption, SelectionChange, SelectionProps, SelectionValue},
    Accordion, AccordionHandle, AccordionSection, RadioGroup, RadioHandle, SurfaceAppearance,
    Token, Typography, UiId,
};
use rndr::*;
use std::time::Duration;

const W: f32 = 640.;
const H: f32 = 420.;

#[derive(Clone, Copy)]
struct Screen {
    radio_parent: Entity,
    radio: RadioHandle,
    accordion: AccordionHandle,
}

fn options() -> Vec<SelectOption> {
    vec![
        SelectOption::new(1, "Light"),
        SelectOption::new(2, "Dark"),
        SelectOption::new(3, "Match system"),
        SelectOption {
            enabled: false,
            ..SelectOption::new(4, "High contrast (soon)")
        },
    ]
}

fn mount_radio(w: &mut World, parent: Entity, selected: u64) -> RadioHandle {
    RadioGroup::mount(
        w,
        parent,
        UiId(10),
        SelectionProps::new("Appearance"),
        &options(),
        Some(OptionId(selected)),
    )
    .unwrap()
}

fn update(w: &mut World) {
    let s = *w.resource::<Screen>().unwrap();
    for change in events::<SelectionChange>(w).to_vec() {
        if change.control != s.radio.root {
            continue;
        }
        if let SelectionValue::Selected(ids) = &change.value {
            if let Some(id) = ids.first() {
                mount_radio(w, s.radio_parent, id.0);
            }
        }
    }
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

fn build() -> (App, Screen) {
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
    let left = card(w, root, Size::Px(250.));
    let radio = mount_radio(w, left, 1);
    let right = card(w, root, Size::Fill);
    let sections = [
        AccordionSection::new(UiId(1), "What is rndr?"),
        AccordionSection::new(UiId(2), "Glass and lighting"),
        AccordionSection::new(UiId(3), "Accessibility"),
    ];
    let accordion = Accordion::mount(w, right, UiId(20), &sections, &[UiId(1)], true).unwrap();
    for (id, body) in [
        (1, "A native application toolkit for Rust, built around an application-owned world."),
        (2, "Node glass refracts the live backdrop, casts a shadow and can merge with its neighbours."),
        (3, "Every widget reports a role, name and state to the platform's assistive technology."),
    ] {
        let slot = accordion.content(w, UiId(id)).unwrap();
        ui::text(w, slot, body, Typography::Secondary).unwrap();
    }
    let screen = Screen {
        radio_parent: left,
        radio,
        accordion,
    };
    w.insert_resource(screen);
    app.add_system(Schedule::Update, update);
    (app, screen)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let (mut app, s) = build();
    if let Some(i) = args.iter().position(|a| a == "--capture") {
        let clock = std::sync::Arc::new(ManualClock::new());
        app.set_clock(clock.clone());
        app.update();
        mount_radio(app.world_mut(), s.radio_parent, 2);
        s.accordion
            .set_open(app.world_mut(), UiId(2), true)
            .unwrap();
        for _ in 0..40 {
            clock.advance(Duration::from_millis(16));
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
            title: "RNDR — Choices".into(),
            size: LogicalSize::new(W, H),
            ..Default::default()
        });
        rndr::run(app);
    }
    Ok(())
}
