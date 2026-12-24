//! The `ui::Sidebar` component over a wave backdrop: a glass panel whose
//! selection pill glides between rows. Click a row, or use Tab and Enter.
//!
//! `--capture PATH` writes a 2x PNG; `--select N` picks row N first;
//! `--reduced` uses the opaque fallback (reduced transparency); `--focus N`
//! gives row N keyboard focus with its ring shown; `--light` uses the light
//! appearance.
use rndr::ui::{
    self,
    controls::{host_intent, HostIntent},
    Sidebar, SidebarHandle, SidebarItem, SidebarProps, SidebarSection, Transparency, UiId,
};
use rndr::*;
use rndr_paint::{Canvas, CanvasPainter, CanvasRegistry, FillRule, Path};

const W: f32 = 560.;
const H: f32 = 420.;
const ITEMS: [(&str, Icon); 4] = [
    ("Home", Icon::House),
    ("Agents", Icon::Users),
    ("Projects", Icon::Folder),
    ("Memory", Icon::Brain),
];
const SETTINGS: u64 = 99;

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
        band(c, 60., 60., 0.6, Color::rgba(0.20, 0.45, 0.55, 0.35));
        band(c, 200., 50., 2.4, Color::rgba(0.12, 0.22, 0.38, 0.30));
        band(c, 280., 40., 4.1, Color::rgba(0.42, 0.30, 0.52, 0.30));
    }
}

#[derive(Clone, Copy)]
struct Screen {
    sidebar: SidebarHandle,
}

fn props(selected: usize) -> SidebarProps {
    let items = ITEMS
        .iter()
        .enumerate()
        .map(|(i, (label, icon))| {
            SidebarItem::new(
                UiId(i as u64 + 1),
                *label,
                HostIntent::Command(i as u64 + 1),
            )
            .icon(*icon)
        })
        .collect();
    SidebarProps {
        sections: vec![SidebarSection::new(items)],
        footer: vec![
            SidebarItem::new(UiId(SETTINGS), "Settings", HostIntent::Command(SETTINGS))
                .icon(Icon::Settings),
        ],
        selected: Some(UiId(selected as u64 + 1)),
        ..SidebarProps::new("Workspace")
    }
}

fn update(w: &mut World) {
    let s = *w.resource::<Screen>().unwrap();
    for request in take_action_intents(w) {
        if let Some(HostIntent::Command(id)) = host_intent(w, &request) {
            s.sidebar.select(w, Some(UiId(id))).unwrap();
        }
    }
}

fn build(selected: usize, appearance: ui::Appearance) -> (App, Screen) {
    let mut app = App::new();
    app.add_plugin(ui::UiPlugin);
    let w = app.world_mut();
    w.insert_resource(Viewport::new(W, H));
    #[cfg(feature = "parley")]
    w.insert_resource::<std::sync::Arc<dyn TextEngine>>(std::sync::Arc::new(ParleyText::bundled()));
    let theme = ui::UiTheme {
        appearance,
        ..Default::default()
    };
    ui::apply_theme_bridge(w, theme);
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
    // Absolute children paint after in-flow ones, in child order: the
    // content layer is absolute too, so it paints over the waves.
    let content = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            padding: 20.,
            ..Layout::row()
        },
        Absolute::fill(0.),
    ));
    set_parent(w, content, root);
    let sidebar = Sidebar::mount(w, content, UiId(1), props(selected)).unwrap();
    let screen = Screen { sidebar };
    w.insert_resource(screen);
    app.add_system(Schedule::Update, update);
    (app, screen)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let arg = |name| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
    };
    let selected = arg("--select").and_then(|n| n.parse().ok()).unwrap_or(0);
    // Light ink for a dark wallpaper, unless asked otherwise.
    let appearance = if args.iter().any(|a| a == "--light") {
        ui::Appearance::Light
    } else {
        ui::Appearance::Dark
    };
    let (mut app, screen) = build(selected, appearance);
    if args.iter().any(|a| a == "--reduced") {
        app.world_mut().insert_resource(Transparency::Reduced);
    }
    if let Some(n) = arg("--focus").and_then(|n| n.parse::<u64>().ok()) {
        app.update();
        let w = app.world_mut();
        if let Some(row) = screen.sidebar.row(w, UiId(n + 1)).ok().flatten() {
            request_focus(w, row);
            w.insert_resource(FocusVisible(true));
        }
    }
    if let Some(path) = arg("--capture") {
        // Two updates: the pill targets the selected row's laid-out rect.
        app.update();
        app.update();
        let frame = rndr_paint::frame(&mut app);
        let mut exporter = rndr::Exporter::new()?;
        let image =
            exporter.render_frame(Some(app.world()), &frame, 2 * W as u32, 2 * H as u32, 2.)?;
        std::fs::write(path, rndr::encode_png(&image)?)?;
    } else {
        app.world_mut().insert_resource(WindowConfig {
            title: "RNDR — Sidebar".into(),
            size: LogicalSize::new(W, H),
            ..Default::default()
        });
        rndr::run(app);
    }
    Ok(())
}
