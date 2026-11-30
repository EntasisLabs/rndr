//! The workspace mock built only from `rndr::ui` components: a glass
//! `Sidebar`, a `SegmentedControl`, skeleton lines and a `Composer`, over a
//! wave backdrop. Click around, or Tab and use the arrow keys.
//!
//! `--capture PATH` writes a 2x PNG; `--reduced` uses the opaque fallback;
//! `--hover X,Y` places the pointer before capturing.
use rndr::ui::{
    self,
    controls::{host_intent, HostIntent},
    selection::{OptionId, SelectOption, SelectionChange, SelectionProps, SelectionValue},
    Composer, ComposerSubmitted, SegmentedControl, SegmentedHandle, Sidebar, SidebarHandle,
    SidebarItem, SidebarProps, SidebarSection, Skeleton, Transparency, Typography, UiId,
};
use rndr::*;
use rndr_paint::{Canvas, CanvasPainter, CanvasRegistry, FillRule, Path};

const W: f32 = 740.;
const H: f32 = 400.;

struct Waves;
impl CanvasPainter for Waves {
    fn paint(&self, _: &World, c: &mut Canvas) {
        let band = |c: &mut Canvas, y0: f32, amp: f32, phase: f32, color: Color| {
            let mut p = Path::builder();
            p.move_to([-20., H + 20.]).line_to([-20., y0]);
            let y = |x: f32| y0 + amp * ((x / W) * std::f32::consts::TAU + phase).sin();
            for i in 0..8 {
                let x0 = -20. + (W + 40.) * i as f32 / 8.;
                let x1 = -20. + (W + 40.) * (i + 1) as f32 / 8.;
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

#[derive(Clone, Copy)]
struct Screen {
    sidebar: SidebarHandle,
    tabs_parent: Entity,
    tabs: SegmentedHandle,
}

fn tab_options() -> Vec<SelectOption> {
    vec![
        SelectOption::new(1, "Chat"),
        SelectOption::new(2, "Work"),
        SelectOption::new(3, "Explore"),
    ]
}
fn mount_tabs(w: &mut World, parent: Entity, selected: u64) -> SegmentedHandle {
    SegmentedControl::mount(
        w,
        parent,
        UiId(30),
        SelectionProps::new("Mode"),
        &tab_options(),
        Some(OptionId(selected)),
    )
    .unwrap()
}

fn update(w: &mut World) {
    let s = *w.resource::<Screen>().unwrap();
    for request in take_action_intents(w) {
        if let Some(HostIntent::Command(id)) = host_intent(w, &request) {
            let _ = s.sidebar.select(w, Some(UiId(id)));
        }
    }
    for change in events::<SelectionChange>(w).to_vec() {
        if change.control == s.tabs.root {
            if let SelectionValue::Selected(ids) = &change.value {
                if let Some(id) = ids.first() {
                    mount_tabs(w, s.tabs_parent, id.0);
                }
            }
        }
    }
    for sent in events::<ComposerSubmitted>(w).to_vec() {
        println!("sent: {}", sent.text);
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
    let mut registry = CanvasRegistry::new();
    registry.insert(1, Waves);
    w.insert_resource(registry);
    let root = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::row()
        },
        Color::rgb(0.2, 0.36, 0.45),
        Gradient::Linear {
            angle: -0.9,
            stops: vec![
                GradientStop::new(0., Color::rgb(0.13, 0.20, 0.30)),
                GradientStop::new(0.45, Color::rgb(0.22, 0.42, 0.50)),
                GradientStop::new(1., Color::rgb(0.45, 0.33, 0.50)),
            ],
        },
    ));
    let waves = w.spawn((
        Layout {
            width: Size::Px(W),
            height: Size::Px(H),
            ..Layout::column()
        },
        Absolute::fill(0.),
        SurfaceSlot { id: 1 },
    ));
    set_parent(w, waves, root);
    // Absolute so it paints over the waves (absolute children paint after
    // in-flow ones, in child order).
    let content = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            padding: 20.,
            gap: 26.,
            ..Layout::row()
        },
        Padding {
            top: 20.,
            right: 10.,
            bottom: 10.,
            left: 20.,
        },
        Absolute::fill(0.),
    ));
    set_parent(w, content, root);

    let items = [
        ("Home", Icon::House),
        ("Agents", Icon::Users),
        ("Projects", Icon::Folder),
        ("Memory", Icon::Brain),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (label, icon))| {
        SidebarItem::new(UiId(i as u64 + 1), label, HostIntent::Command(i as u64 + 1)).icon(icon)
    })
    .collect();
    let sidebar = Sidebar::mount(
        w,
        content,
        UiId(10),
        SidebarProps {
            sections: vec![SidebarSection::new(items)],
            footer: vec![
                SidebarItem::new(UiId(9), "Settings", HostIntent::Command(9)).icon(Icon::Settings),
            ],
            selected: Some(UiId(1)),
            width: 188.,
            ..SidebarProps::new("Workspace")
        },
    )
    .unwrap();

    // Room on the right and bottom for the glass shadows, which are clipped
    // by their parent like any shadow.
    let main = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            gap: 12.,
            ..Layout::column()
        },
        Padding {
            top: 0.,
            right: 10.,
            bottom: 10.,
            left: 0.,
        },
    ));
    set_parent(w, main, content);
    let top = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Px(68.),
            ..Layout::row()
        },
        Align {
            justify: Justify::End,
            items: Items::Start,
        },
    ));
    set_parent(w, top, main);
    let tabs = mount_tabs(w, top, 1);
    let title = ui::text(w, main, "Your continuum.", Typography::Title).unwrap();
    w.insert(
        title,
        TextStyle {
            size: 32.,
            weight: 700,
            ..Default::default()
        },
    );
    ui::text(
        w,
        main,
        "What would you like to work on?",
        Typography::Secondary,
    )
    .unwrap();
    let lines = w.spawn((Layout {
        width: Size::Fill,
        gap: 18.,
        padding: 6.,
        ..Layout::column()
    },));
    set_parent(w, lines, main);
    for (i, width) in [420., 370., 318.].into_iter().enumerate() {
        Skeleton::mount(w, lines, UiId(40 + i as u64), Size::Px(width), 11.).unwrap();
    }
    let spacer = w.spawn((Layout {
        width: Size::Fill,
        height: Size::Fill,
        ..Layout::column()
    },));
    set_parent(w, spacer, main);
    Composer::mount(w, main, UiId(50), "Message", "Message Medousa…").unwrap();

    w.insert_resource(Screen {
        sidebar,
        tabs_parent: top,
        tabs,
    });
    app.add_system(Schedule::Update, update);
    app
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let mut app = build();
    if args.iter().any(|a| a == "--reduced") {
        app.world_mut().insert_resource(Transparency::Reduced);
    }
    if let Some(i) = args.iter().position(|a| a == "--capture") {
        let clock = std::sync::Arc::new(ManualClock::new());
        app.set_clock(clock.clone());
        for _ in 0..3 {
            app.update();
        }
        // `--hover X,Y` places the pointer (logical points) before capturing.
        let hover = args
            .iter()
            .position(|a| a == "--hover")
            .and_then(|i| args.get(i + 1))
            .and_then(|v| v.split_once(','))
            .and_then(|(x, y)| Some([x.parse().ok()?, y.parse().ok()?]));
        if let Some(p) = hover {
            app.world_mut()
                .resource_mut::<Input>()
                .unwrap()
                .pointer
                .position = p;
            // Let the hover fill finish fading in.
            for _ in 0..20 {
                clock.advance(std::time::Duration::from_millis(16));
                app.update();
            }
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
            title: "RNDR — Workspace".into(),
            size: LogicalSize::new(W, H),
            ..Default::default()
        });
        rndr::run(app);
    }
    Ok(())
}
