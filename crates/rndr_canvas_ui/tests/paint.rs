use rndr_canvas::text::EstimateMeasure;
use rndr_canvas::*;
use rndr_canvas_ui::paint::*;
use rndr_core::{Color, World};
use rndr_paint::Canvas;

fn rect(id: &str, x: f64, fill: &str) -> Node {
    Node::new(
        id,
        Content::Shape {
            shape: ShapeKind::Rectangle,
            fill: fill.into(),
            stroke: "#000000".into(),
            stroke_width: 2.0,
            line: None,
        },
        Transform {
            x,
            y: 0.0,
            width: 100.0,
            height: 50.0,
            rotation: 0.0,
        },
    )
}

#[test]
fn colors_parse_short_long_and_alpha_forms() {
    assert_eq!(parse_color("#fff"), Color::rgba(1.0, 1.0, 1.0, 1.0));
    assert_eq!(parse_color("#ff000080").a, 128.0 / 255.0);
    assert_eq!(parse_color("transparent").a, 0.0);
    assert_eq!(
        parse_color("#00f8"),
        Color::rgba(0.0, 0.0, 1.0, 136.0 / 255.0)
    );
}

#[test]
fn utf16_offsets_map_to_byte_boundaries() {
    let text = "a😀é";
    assert_eq!(utf16_to_byte(text, 0), 0);
    assert_eq!(utf16_to_byte(text, 1), 1);
    assert_eq!(utf16_to_byte(text, 3), 5);
    assert_eq!(utf16_to_byte(text, 4), 7);
    assert_eq!(utf16_to_byte(text, 99), text.len());
}

#[test]
fn ink_outline_follows_points_and_widens_with_pressure() {
    let brush = Brush {
        size: 8.0,
        ..Brush::default()
    };
    let points = |p: f64| -> Vec<InkPoint> {
        (0..10)
            .map(|i| InkPoint {
                pressure: Some(p),
                ..InkPoint::new(i as f64 * 10.0, 0.0)
            })
            .collect()
    };
    let light = ink_outline(&brush, &points(0.2)).bounds().unwrap();
    let heavy = ink_outline(&brush, &points(1.0)).bounds().unwrap();
    assert!(light.w >= 89.0 && light.w <= 100.0, "{light:?}");
    assert!(heavy.h > light.h, "{light:?} {heavy:?}");
    let dot = ink_outline(&brush, &[InkPoint::new(5.0, 5.0)])
        .bounds()
        .unwrap();
    assert!(dot.w > 0.0 && (dot.w - dot.h).abs() < 0.5);
}

#[test]
fn visual_bounds_include_stroke_and_shadow() {
    let mut node = rect("a", 10.0, "#ff0000");
    let plain = visual_bounds(
        &Scene {
            nodes: vec![node.clone()],
            ..Scene::default()
        },
        &EstimateMeasure,
    )
    .unwrap();
    assert!(
        plain.x < 10.0 && plain.width > 100.0,
        "stroke widens the box: {plain:?}"
    );
    node.appearance = Some(Appearance {
        corner_radius: 0.0,
        shadow: Some(Shadow {
            x: 0.0,
            y: 20.0,
            blur: 10.0,
            color: "#000000".into(),
            opacity: 0.5,
        }),
    });
    let shadowed = visual_bounds(
        &Scene {
            nodes: vec![node],
            ..Scene::default()
        },
        &EstimateMeasure,
    )
    .unwrap();
    assert!(
        shadowed.y + shadowed.height > plain.y + plain.height + 20.0,
        "{shadowed:?}"
    );
    assert!(visual_bounds(&Scene::default(), &EstimateMeasure).is_none());
}

#[test]
fn hidden_nodes_and_their_children_are_not_painted() {
    let world = World::new();
    let paint = |nodes: Vec<Node>| {
        let mut canvas = Canvas::new();
        paint_scene(
            &mut canvas,
            &world,
            &Scene {
                nodes,
                ..Scene::default()
            },
            &ImageIds::new(),
            &EstimateMeasure,
        );
        canvas.into_scene().commands.len()
    };
    let background = paint(vec![]);
    let one = paint(vec![rect("a", 0.0, "#ff0000")]);
    assert!(one > background);
    let mut frame = Node::new(
        "f",
        Content::Frame {
            name: "F".into(),
            background: "#ffffff".into(),
        },
        Transform {
            x: 0.0,
            y: 0.0,
            width: 300.0,
            height: 300.0,
            rotation: 0.0,
        },
    );
    let child = rect("c", 10.0, "#00ff00").with_parent("f");
    let shown = paint(vec![frame.clone(), child.clone()]);
    frame.visible = false;
    assert_eq!(paint(vec![frame, child]), background);
    assert!(shown > one);
}

#[test]
fn painting_skips_nodes_outside_the_visible_rectangle() {
    let world = World::new();
    let count = |nodes: &[Node], visible: Option<Rect>| {
        let mut canvas = Canvas::new();
        paint_nodes(
            &mut canvas,
            &world,
            "transparent",
            nodes,
            &ImageIds::new(),
            &EstimateMeasure,
            visible,
        );
        canvas.into_scene().commands.len()
    };
    let view = Some(Rect::new(0.0, 0.0, 200.0, 200.0));
    let one = count(&[rect("in", 50.0, "#ff0000")], view);
    assert!(one > 0);
    // Far off screen: nothing.
    assert_eq!(count(&[rect("far", 5000.0, "#ff0000")], view), 0);
    // Straddling the edge: painted.
    assert_eq!(count(&[rect("edge", 190.0, "#ff0000")], view), one);
    // Off screen, but its shadow reaches in: painted.
    let mut shadowed = rect("shadowed", 230.0, "#ff0000");
    shadowed.appearance = Some(Appearance {
        corner_radius: 0.0,
        shadow: Some(Shadow {
            x: -40.0,
            y: 0.0,
            blur: 8.0,
            color: "#000000".into(),
            opacity: 0.3,
        }),
    });
    assert!(count(std::slice::from_ref(&shadowed), view) > 0);
    // A frame off screen skips its children; one in view paints only the
    // children in view.
    let frame = |id: &str, x: f64| {
        Node::new(
            id,
            Content::Frame {
                name: id.into(),
                background: "#ffffff".into(),
            },
            Transform {
                x,
                y: 0.0,
                width: 400.0,
                height: 100.0,
                rotation: 0.0,
            },
        )
    };
    let off = [
        frame("f", 5000.0),
        rect("c", 10.0, "#00ff00").with_parent("f"),
    ];
    assert_eq!(count(&off, view), 0);
    let on = [
        frame("f", 0.0),
        rect("c1", 10.0, "#00ff00").with_parent("f"),
        rect("c2", 300.0, "#00ff00").with_parent("f"),
    ];
    let culled = count(&on, view);
    assert!(culled < count(&on, None), "the child at 300 is skipped");
    // `paint_scene` still paints everything.
    let mut canvas = Canvas::new();
    paint_scene(
        &mut canvas,
        &world,
        &Scene {
            nodes: vec![rect("far", 5000.0, "#ff0000")],
            ..Scene::default()
        },
        &ImageIds::new(),
        &EstimateMeasure,
    );
    assert!(!canvas.into_scene().commands.is_empty());
}
