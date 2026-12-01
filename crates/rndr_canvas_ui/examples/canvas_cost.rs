//! Cost probe for large boards: how scene access, painting, the overlay and
//! editor frames scale with node count. Run it in release:
//!
//! ```text
//! cargo run --release -p rndr_canvas_ui --example canvas_cost
//! ```
use std::sync::Arc;
use std::time::Instant;

use rndr_canvas::text::EstimateMeasure;
use rndr_canvas::*;
use rndr_canvas_ui::editor::{CanvasEditor, EditorInput, PointerInput};
use rndr_canvas_ui::minimap;
use rndr_canvas_ui::overlay::{paint_overlay, OverlayTheme};
use rndr_canvas_ui::paint::{paint_nodes, paint_scene, ImageIds};
use rndr_core::World;
use rndr_paint::Canvas;

/// A board of `n` nodes on a grid: rectangles, ellipses, ink, text and
/// arrows, a tenth of them inside frames.
fn board(n: usize) -> Scene {
    let mut nodes = Vec::with_capacity(n);
    let cols = (n as f64).sqrt().ceil() as usize;
    let mut frame = None;
    for i in 0..n {
        let (x, y) = ((i % cols) as f64 * 140.0, (i / cols) as f64 * 120.0);
        let t = |w, h| Transform {
            x,
            y,
            width: w,
            height: h,
            rotation: 0.0,
        };
        let id = format!("n{i}");
        let node = match i % 10 {
            0 => {
                frame = Some(id.clone());
                Node::new(
                    id,
                    Content::Frame {
                        name: format!("Frame {i}"),
                        background: "#ffffff".into(),
                    },
                    t(130.0, 110.0),
                )
            }
            1 if frame.is_some() => Node::new(
                id,
                Content::Shape {
                    shape: ShapeKind::Rectangle,
                    fill: "#ffe066".into(),
                    stroke: "#1e1e1e".into(),
                    stroke_width: 2.0,
                    line: None,
                },
                Transform {
                    x: 10.0,
                    y: 10.0,
                    ..t(60.0, 40.0)
                },
            )
            .with_parent(frame.as_deref().unwrap()),
            2 | 3 => Node::new(
                id,
                Content::Shape {
                    shape: if i % 2 == 0 {
                        ShapeKind::Ellipse
                    } else {
                        ShapeKind::Star
                    },
                    fill: "#a5d8ff".into(),
                    stroke: "#1e1e1e".into(),
                    stroke_width: 2.0,
                    line: None,
                },
                t(100.0, 80.0),
            ),
            4 | 5 => Node::new(
                id,
                Content::Ink {
                    color: "#e03131".into(),
                    input: InputKind::Pen,
                    brush: Brush::default(),
                    points: (0..20)
                        .map(|k| {
                            let x = f64::from(k) * 5.0;
                            InkPoint::new(x, 30.0 + (x / 10.0).sin() * 20.0)
                        })
                        .collect(),
                },
                t(100.0, 60.0),
            ),
            6 => Node::new(
                id,
                Content::Text {
                    text: "A note on the board".into(),
                    color: "#1e1e1e".into(),
                    font_family: "Inter".into(),
                    font_size: 16.0,
                    font_weight: None,
                    font_style: None,
                },
                t(120.0, 22.0),
            ),
            7 if i > 4 => rndr_canvas::geometry::set_line_endpoints(
                &Node::new(
                    id,
                    Content::Shape {
                        shape: ShapeKind::Line,
                        fill: "transparent".into(),
                        stroke: "#1971c2".into(),
                        stroke_width: 2.0,
                        line: Some(Line {
                            end_arrow: true,
                            start_binding: Some(Binding {
                                node_id: format!("n{}", i - 4),
                                anchor: LinePoint { x: 0.5, y: 0.5 },
                            }),
                            ..Line::new(LinePoint::default(), LinePoint::default())
                        }),
                    },
                    Transform::default(),
                ),
                Vec2::new(x, y),
                Vec2::new(x + 100.0, y + 60.0),
            ),
            _ => Node::new(
                id,
                Content::Shape {
                    shape: ShapeKind::Rectangle,
                    fill: "#b2f2bb".into(),
                    stroke: "#1e1e1e".into(),
                    stroke_width: 2.0,
                    line: None,
                },
                t(100.0, 80.0),
            ),
        };
        nodes.push(node);
    }
    Scene {
        nodes,
        ..Scene::default()
    }
}

fn time<T>(runs: u32, mut f: impl FnMut() -> T) -> f64 {
    f();
    let start = Instant::now();
    for _ in 0..runs {
        std::hint::black_box(f());
    }
    start.elapsed().as_secs_f64() * 1000.0 / f64::from(runs)
}

fn main() {
    let world = World::new();
    let images = ImageIds::new();
    let theme = OverlayTheme::default();
    println!(
        "{:>6} {:>9} {:>9} {:>9} {:>9} {:>9} {:>9} {:>9} {:>8}",
        "nodes", "all ms", "view ms", "ovl ms", "map ms", "hover ms", "drag ms", "save ms", "cmds"
    );
    for n in [1_000, 5_000, 10_000] {
        let store = Arc::new(MemoryStore::new());
        store
            .create(CreateRequest {
                id: "b".into(),
                title: "B".into(),
                scene: board(n),
            })
            .unwrap();
        let mut editor = CanvasEditor::open(store, "b").unwrap();
        // A typical view: zoomed in on one corner of the board.
        editor.camera = Camera {
            pan_x: 0.0,
            pan_y: 0.0,
            zoom: 1.0,
        };
        let runs = if n > 5_000 { 5 } else { 20 };
        let scene = editor.scene();
        let all_ms = time(runs, || {
            let mut canvas = Canvas::new();
            paint_scene(&mut canvas, &world, &scene, &images, &EstimateMeasure);
        });
        // What the view paints each frame: the shown nodes, culled to a
        // 1280x800 window.
        let visible = Rect::new(-64.0, -64.0, 1280.0 + 128.0, 800.0 + 128.0);
        let mut commands = 0;
        let paint_ms = time(runs, || {
            let mut canvas = Canvas::new();
            paint_nodes(
                &mut canvas,
                &world,
                editor.background(),
                &editor.shown_nodes(),
                &images,
                &EstimateMeasure,
                Some(visible),
            );
            commands = canvas.into_scene().commands.len();
        });
        // The minimap cold (after an edit), and as the view draws it while
        // the document is unchanged.
        let cold_ms = time(runs, || {
            let shown = editor.shown_nodes();
            let p = minimap::projection(&shown, editor.camera, [1280.0, 800.0]).unwrap();
            let mut canvas = Canvas::new();
            minimap::paint(&mut canvas, &shown, &p, theme.minimap);
        });
        let content = minimap::content(&editor.shown_nodes());
        let p = minimap::projection_of(content, editor.camera, [1280.0, 800.0]).unwrap();
        let silhouette = minimap::Silhouette::new(&editor.shown_nodes(), &p);
        let map_ms = time(runs, || {
            let p = minimap::projection_of(content, editor.camera, [1280.0, 800.0]).unwrap();
            let mut canvas = Canvas::new();
            minimap::paint_silhouette(&mut canvas, &silhouette, &p, theme.minimap);
        });
        println!("{n:>6} minimap cold {cold_ms:.2} ms");
        editor.select(&["n8".into()]);
        let overlay_ms = time(runs, || {
            let mut canvas = Canvas::new();
            paint_overlay(&mut canvas, &editor, &EstimateMeasure, &theme);
        });
        let mut t = 0.0;
        let mut frame = |editor: &mut CanvasEditor, pointer: PointerInput| {
            t += 16.0;
            editor.handle(
                &EditorInput {
                    pointer: Some(pointer),
                    viewport: [1280.0, 800.0],
                    time_ms: t,
                    ..EditorInput::default()
                },
                &EstimateMeasure,
            );
        };
        let mut x = 0.0;
        let hover_ms = time(runs, || {
            x = (x + 7.0) % 800.0;
            frame(
                &mut editor,
                PointerInput {
                    position: [x, 300.0],
                    ..PointerInput::default()
                },
            );
        });
        // Press on n8 (at column 8, row 0) and drag it.
        frame(
            &mut editor,
            PointerInput {
                position: [8.0 * 140.0 + 50.0, 40.0],
                pressed: true,
                down: true,
                ..PointerInput::default()
            },
        );
        let mut dx = 0.0;
        let drag_ms = time(runs, || {
            dx += 5.0;
            frame(
                &mut editor,
                PointerInput {
                    position: [8.0 * 140.0 + 50.0 + dx, 40.0 + dx],
                    down: true,
                    ..PointerInput::default()
                },
            );
        });
        // Release the drag (which saves the move), then press and drag
        // again; time only the releases.
        let mut saves = 0.0;
        for k in 0..3 {
            let at = [8.0 * 140.0 + 50.0 + dx, 40.0 + dx];
            let start = Instant::now();
            frame(
                &mut editor,
                PointerInput {
                    position: at,
                    released: true,
                    ..PointerInput::default()
                },
            );
            saves += start.elapsed().as_secs_f64() * 1000.0;
            frame(
                &mut editor,
                PointerInput {
                    position: at,
                    pressed: true,
                    down: true,
                    ..PointerInput::default()
                },
            );
            dx += 20.0 + f64::from(k) as f32;
            frame(
                &mut editor,
                PointerInput {
                    position: [8.0 * 140.0 + 50.0 + dx, 40.0 + dx],
                    down: true,
                    ..PointerInput::default()
                },
            );
        }
        let commit_ms = saves / 3.0;
        assert!(editor.mutation().can_undo, "the moves were saved");
        println!(
            "{n:>6} {all_ms:>9.2} {paint_ms:>9.2} {overlay_ms:>9.2} {map_ms:>9.2} {hover_ms:>9.2} {drag_ms:>9.2} {commit_ms:>9.2} {commands:>8}"
        );
    }
}
