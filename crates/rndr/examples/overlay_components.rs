//! cargo run -p rndr --features ui --example overlay_components
//! `--capture PATH` writes a 2x PNG; `--dark` and `--lit` (scene-lit shadows)
//! change the theme, and `--dialog` opens a modal dialog before the capture.
use rndr::ui::palette::PaletteProps;
use rndr::ui::{
    self, ComboBox, ComboBoxChanged, ComboBoxHandle, ComboOption, HoverCard, ToastStack,
    ToastStackHandle, UiId,
};
use rndr::*;
use std::time::Duration;
struct Demo {
    stack: ToastStackHandle,
    combo: ComboBoxHandle,
    preview: Entity,
}
fn update(world: &mut World) {
    let selected = events::<ComboBoxChanged>(world)
        .iter()
        .map(|e| e.id.0)
        .collect::<Vec<_>>();
    let notify = world
        .resource::<Fired>()
        .is_some_and(|f| f.name.as_deref() == Some("notify"));
    let stack = world.resource::<Demo>().unwrap().stack;
    for id in selected {
        let _ = stack.push(
            world,
            &format!("Selected environment {id}"),
            Some(Duration::from_secs(5)),
        );
    }
    if notify {
        let _ = stack.push(
            world,
            "Saved. Your workspace is up to date.",
            Some(Duration::from_secs(5)),
        );
    }
}
fn build(dark: bool, lit: bool) -> App {
    let mut app = App::new();
    app.add_plugin(ui::UiPlugin);
    let world = app.world_mut();
    world.insert_resource(Viewport::new(760., 560.));
    ui::apply_theme_bridge(
        world,
        ui::UiTheme {
            appearance: if dark {
                ui::Appearance::Dark
            } else {
                ui::Appearance::Light
            },
            lighting: if lit {
                ui::SurfaceLighting::Scene
            } else {
                ui::SurfaceLighting::Authored
            },
            ..Default::default()
        },
    );
    #[cfg(feature = "parley")]
    world.insert_resource::<std::sync::Arc<dyn TextEngine>>(std::sync::Arc::new(
        ParleyText::bundled(),
    ));
    let root = world.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            padding: 32.,
            gap: 20.,
            ..Layout::column()
        },
        Focusable,
        TabStop(false),
        ui::UiStyle {
            background: Some(ui::Token::Canvas.into()),
            ..Default::default()
        },
    ));
    let heading = ui::text(
        world,
        root,
        "Overlays, without losing your place",
        ui::Typography::Title,
    )
    .unwrap();
    world.get_mut::<Layout>(heading).unwrap().height = Size::Px(40.);
    let row = world.spawn((Layout {
        width: Size::Fill,
        gap: 24.,
        ..Layout::row()
    },));
    set_parent(world, row, root);
    let mut props = PaletteProps::new("Environment");
    props.width = 320.;
    props.list_height = 160.;
    props.placeholder = "Choose an environment".into();
    let mut disabled = ComboOption::new(3, "Production (unavailable)");
    disabled.enabled = false;
    let combo = ComboBox::mount(
        world,
        row,
        UiId(1),
        props,
        &[
            ComboOption::new(1, "Development"),
            ComboOption::new(2, "Staging"),
            disabled,
        ],
    )
    .unwrap();
    let preview = world.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Px(40.),
            padding: 8.,
            ..Layout::column()
        },
        Focusable,
        AccessMark(AccessRole::Group),
        Semantics {
            name: Some("Workspace details preview".into()),
            ..Default::default()
        },
        ui::UiStyle {
            background: Some(ui::Token::Raised.into()),
            corner: Some(ui::Corner::Control),
            ..Default::default()
        },
    ));
    set_parent(world, preview, row);
    ui::text(
        world,
        preview,
        "Hover or Tab here for details",
        ui::Typography::Label,
    )
    .unwrap();
    let card = HoverCard::new(world, preview, "Workspace details").unwrap();
    ui::text(world, card.root, "RNDR workspace", ui::Typography::Emphasis).unwrap();
    ui::text(
        world,
        card.root,
        "A rich anchored preview. Cross into this card; keyboard focus stays put.",
        ui::Typography::Label,
    )
    .unwrap();
    let notify = world.spawn((
        Layout {
            width: Size::Px(180.),
            height: Size::Px(40.),
            padding: 8.,
            ..Layout::column()
        },
        Button::new("notify"),
        Focusable,
        ui::UiStyle {
            background: Some(ui::Token::Raised.into()),
            corner: Some(ui::Corner::Control),
            ..Default::default()
        },
    ));
    set_parent(world, notify, root);
    ui::text(world, notify, "Show notification", ui::Typography::Label).unwrap();
    let stack = ToastStack::new(world, root, 3).unwrap();
    stack
        .push(world, "Welcome. Toasts never take focus.", None)
        .unwrap();
    stack
        .push(
            world,
            "Choose an environment or show another toast.",
            Some(Duration::from_secs(8)),
        )
        .unwrap();
    world.insert_resource(Demo {
        stack,
        combo,
        preview,
    });
    request_focus(world, root);
    app.add_system(Schedule::Update, update);
    app
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = std::env::args().collect::<Vec<_>>();
    let mut app = build(
        args.iter().any(|a| a == "--dark"),
        args.iter().any(|a| a == "--lit"),
    );
    if let Some(i) = args.iter().position(|a| a == "--capture") {
        let clock = std::sync::Arc::new(ManualClock::new());
        app.set_clock(clock.clone());
        for _ in 0..3 {
            app.update();
        }
        let demo = app.world().resource::<Demo>().unwrap();
        let combo = demo.combo;
        let preview = demo.preview;
        request_focus(app.world_mut(), combo.field);
        let r = *app.world().get::<Rect>(preview).unwrap();
        app.world_mut()
            .resource_mut::<Input>()
            .unwrap()
            .pointer
            .position = [r.x + 12., r.y + 12.];
        app.update();
        clock.advance(Duration::from_millis(280));
        for _ in 0..3 {
            app.update();
        }
        // AnchoredPopup owns a separate reveal transition after debounce.
        // Settle it too, without wall-clock sleeps or changing native behavior.
        clock.advance(Duration::from_millis(250));
        for _ in 0..3 {
            app.update();
        }
        if args.iter().any(|a| a == "--dialog") {
            let root = app.world().resource::<Demo>().unwrap().preview;
            let w = app.world_mut();
            let dialog = ui::Dialog::new(w, root, "Switch environment").expect("dialog");
            ui::text(
                w,
                dialog.root,
                "Switch environment?",
                ui::Typography::Emphasis,
            )
            .expect("title");
            ui::text(
                w,
                dialog.root,
                "Open panes keep their place; running tasks continue.",
                ui::Typography::Label,
            )
            .expect("body");
            dialog.open(w, None).expect("open");
            for _ in 0..20 {
                clock.advance(Duration::from_millis(16));
                app.update();
            }
        }
        let frame = rndr_paint::frame(&mut app);
        let image =
            rndr::Exporter::new()?.render_frame(Some(app.world()), &frame, 1520, 1120, 2.)?;
        std::fs::write(
            args.get(i + 1).ok_or("capture path required")?,
            rndr::encode_png(&image)?,
        )?;
    } else {
        app.world_mut().insert_resource(WindowConfig {
            title: "RNDR — Overlay components".into(),
            size: LogicalSize::new(760., 560.),
            ..Default::default()
        });
        rndr::run(app);
    }
    Ok(())
}
