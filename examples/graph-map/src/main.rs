//! A context map: sessions, the threads they spun, notes and claims, laid
//! out by force. Drag a node to move it, drag space or scroll to pan, hold
//! the primary key and scroll (or pinch) to zoom, and double-click a node
//! to open it. `F` fits the whole map.
//!
//! ```text
//! cargo run -p graph-map
//! cargo run -p graph-map -- --export map.png          # settled overview
//! cargo run -p graph-map -- --export focus.png --focus # a session in focus
//! ```

use rndr_core::{
    set_parent, App, Color, Layout, LogicalKey, LogicalSize, ManualClock, Schedule, Size,
    SurfaceSlot, TextEngine, Viewport, WindowConfig, World,
};
use rndr_graph::{
    seed_near, view, Bend, Edge, EdgeStyle, Graph, GraphTheme, GraphView, Node, NodeStyle, Shape,
};
use rndr_render::{encode_png, Exporter};
use rndr_ui::{apply_theme_bridge, Token, UiPlugin, UiTheme};
use std::sync::Arc;
use std::time::Duration;

const WIDTH: f32 = 1200.0;
const HEIGHT: f32 = 780.0;
const SLOT: u64 = 1;

/// An HSL color, `h` in degrees.
fn hsl(h: f32, s: f32, l: f32, a: f32) -> Color {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = (h.rem_euclid(360.0)) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    Color::rgba(r + m, g + m, b + m, a)
}

#[derive(Clone, Copy)]
enum Kind {
    Session,
    Thread,
    Note,
    Claim,
}

impl Kind {
    fn hue(self) -> f32 {
        match self {
            Kind::Session => 265.0,
            Kind::Thread => 168.0,
            Kind::Claim => 32.0,
            Kind::Note => 210.0,
        }
    }
}

fn node(id: String, label: &str, kind: Kind, seed: Option<[f64; 2]>) -> Node {
    let (shape, radius, mass) = match kind {
        Kind::Session => (Shape::Circle, 14.0, 2.9),
        Kind::Thread => (Shape::RoundedSquare, 8.0, 1.4),
        Kind::Note => (Shape::Hexagon, 7.0, 1.1),
        Kind::Claim => (Shape::Diamond, 6.0, 1.0),
    };
    let h = kind.hue();
    Node {
        id,
        label: label.into(),
        shape,
        radius,
        mass,
        style: NodeStyle {
            fill: hsl(h, 0.46, 0.34, 1.0),
            stroke: hsl(h, 0.7, 0.68, 1.0),
            glow: hsl(h, 0.8, 0.62, 0.55),
        },
        seed,
    }
}

fn edge(from: &str, to: &str, kind: &str, ink: Color) -> Edge {
    let (distance, strength, while_dragging, width, dash, bend, alpha) = match kind {
        "chain" => (
            256.0,
            0.018,
            0.0,
            1.6,
            Vec::new(),
            Bend::Proportional {
                ratio: 0.18,
                max: 36.0,
            },
            0.32,
        ),
        "sequence" => (64.0, 0.32, 1.0, 1.1, vec![3.0, 5.0], Bend::Fixed(16.0), 0.4),
        "tag" => (110.0, 0.06, 0.2, 1.0, vec![2.0, 6.0], Bend::Fixed(8.0), 0.3),
        _ => (90.0, 0.38, 1.0, 1.2, Vec::new(), Bend::Fixed(8.0), 0.42),
    };
    Edge {
        from: from.into(),
        to: to.into(),
        distance,
        strength,
        while_dragging,
        style: EdgeStyle {
            color: ink.with_alpha(ink.a * alpha),
            width,
            dash,
            bend,
        },
    }
}

/// Six sessions in a chain, each with a few threads and claims, and notes
/// tagging across them. Edges are drawn in `ink`.
fn sample(ink: Color) -> Graph {
    const SESSIONS: [&str; 6] = [
        "Onboarding flow",
        "Sync engine",
        "Billing retry",
        "Search ranking",
        "Release notes",
        "Perf budget",
    ];
    const THREADS: [&str; 8] = [
        "Draft plan",
        "Review pass",
        "Bug triage",
        "Spike",
        "Follow-up",
        "Design doc",
        "Migration",
        "Benchmarks",
    ];
    const CLAIMS: [&str; 5] = [
        "Cache is cold on start",
        "Retries double-charge",
        "Index lags writes",
        "p95 under 40 ms",
        "Schema v3 is safe",
    ];
    let mut g = Graph::default();
    for (s, title) in SESSIONS.iter().enumerate() {
        let angle = s as f64 / SESSIONS.len() as f64 * std::f64::consts::TAU;
        let at = [600.0 + angle.cos() * 220.0, 380.0 + angle.sin() * 160.0];
        let sid = format!("s{s}");
        g.nodes
            .push(node(sid.clone(), title, Kind::Session, Some(at)));
        if s > 0 {
            g.edges
                .push(edge(&format!("s{}", s - 1), &sid, "chain", ink));
        }
        let threads = 2 + s % 3;
        let mut last: Option<String> = None;
        for t in 0..threads {
            let tid = format!("s{s}t{t}");
            let label = THREADS[(s * 3 + t) % THREADS.len()];
            g.nodes.push(node(
                tid.clone(),
                label,
                Kind::Thread,
                Some(seed_near(at, t)),
            ));
            g.edges.push(edge(&sid, &tid, "thread", ink));
            if let Some(prev) = &last {
                g.edges.push(edge(prev, &tid, "sequence", ink));
            }
            last = Some(tid);
        }
        if s % 2 == 0 {
            let cid = format!("c{s}");
            let label = CLAIMS[s / 2 % CLAIMS.len()];
            g.nodes.push(node(
                cid.clone(),
                label,
                Kind::Claim,
                Some(seed_near(at, 7)),
            ));
            g.edges.push(edge(&format!("s{s}t0"), &cid, "claim", ink));
        }
    }
    for (n, (title, tags)) in [
        ("Caching notes", [0, 1]),
        ("Pricing FAQ", [2, 4]),
        ("Ranking ideas", [3, 5]),
        ("Launch checklist", [4, 0]),
    ]
    .into_iter()
    .enumerate()
    {
        let nid = format!("n{n}");
        g.nodes.push(node(nid.clone(), title, Kind::Note, None));
        for t in tags {
            g.edges.push(edge(&nid, &format!("s{t}"), "tag", ink));
        }
    }
    g
}

fn app() -> App {
    let mut app = App::new();
    let engine: Arc<dyn TextEngine> = Arc::new(rndr_render::ParleyText::bundled());
    app.world_mut().insert_resource(engine);
    app.add_plugin(UiPlugin);
    let theme = UiTheme::default();
    let backdrop = theme.color(Token::Canvas);
    let label = theme.color(Token::Secondary);
    let ink = theme.color(Token::Tertiary);
    apply_theme_bridge(app.world_mut(), theme);
    app.world_mut()
        .insert_resource(Viewport::new(WIDTH, HEIGHT));
    let world = app.world_mut();
    let stage = world.spawn((Layout {
        width: Size::Fill,
        height: Size::Fill,
        ..Layout::column()
    },));
    let slot = world.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            min_width: 0.0,
            min_height: 0.0,
            ..Layout::column()
        },
        SurfaceSlot { id: SLOT },
    ));
    set_parent(world, slot, stage);
    let mut graph = GraphView::new(sample(ink), SLOT);
    graph.theme = GraphTheme {
        backdrop,
        label: Some(label),
        ..GraphTheme::default()
    };
    view::install(world, graph);
    app.add_system_front(Schedule::Input, view::take_wheel);
    app.add_system(Schedule::Update, |world: &mut World| {
        let fit = world.resource::<rndr_core::Input>().is_some_and(|i| {
            i.keys.iter().any(|k| {
                !k.released
                    && matches!(k.logical, LogicalKey::Character(c) if c.eq_ignore_ascii_case(&'f'))
            })
        });
        view::update(world);
        if let Some(v) = world.resource_mut::<GraphView>() {
            if fit {
                v.fit();
            }
            for id in v.take_activated() {
                let label = v.graph().node(&id).map_or(id.clone(), |n| n.label.clone());
                println!("open {label}");
            }
        }
    });
    app
}

fn export(path: &str, focus: bool) -> Result<(), Box<dyn std::error::Error>> {
    let mut app = app();
    let clock = ManualClock::handle();
    app.set_clock(Arc::clone(&clock) as Arc<dyn rndr_core::clock::Clock>);
    // Settle, fit, and in focus mode select a session so its neighborhood
    // stands out, all on a stepped clock so the result is the same each run.
    for i in 0..480 {
        clock.advance(Duration::from_secs_f64(1.0 / 60.0));
        if focus && i == 400 {
            if let Some(v) = app.world_mut().resource_mut::<GraphView>() {
                v.selected = Some("s1".into());
            }
        }
        rndr_paint::frame(&mut app);
    }
    let frame = rndr_paint::frame(&mut app);
    let image = Exporter::new()?.render_frame(
        Some(app.world()),
        &frame,
        WIDTH as u32,
        HEIGHT as u32,
        1.0,
    )?;
    std::fs::write(path, encode_png(&image)?)?;
    println!("wrote {path} ({}x{})", image.width, image.height);
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(path) = args
        .iter()
        .position(|a| a == "--export")
        .and_then(|i| args.get(i + 1))
    {
        if let Err(err) = export(path, args.iter().any(|a| a == "--focus")) {
            eprintln!("export: {err}");
            std::process::exit(1);
        }
        return;
    }
    let mut app = app();
    app.world_mut().insert_resource(WindowConfig {
        title: "Graph map".into(),
        size: LogicalSize {
            width: WIDTH,
            height: HEIGHT,
        },
        ..WindowConfig::default()
    });
    rndr_render::run(app);
}
