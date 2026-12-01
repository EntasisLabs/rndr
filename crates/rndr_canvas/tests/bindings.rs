//! Arrows attached to nodes: finding attachments, routing to outlines,
//! following moves, letting go, and bent lines.
use std::collections::BTreeSet;

use rndr_canvas::bindings::{self, binding_at, follow, route, GAP};
use rndr_canvas::geometry::set_line_endpoints;
use rndr_canvas::*;

fn rect(id: &str, x: f64, y: f64, w: f64, h: f64, rotation: f64, kind: ShapeKind) -> Node {
    Node::new(
        id,
        Content::Shape {
            shape: kind,
            fill: "#ffffff".into(),
            stroke: "#000000".into(),
            stroke_width: 2.0,
            line: None,
        },
        Transform {
            x,
            y,
            width: w,
            height: h,
            rotation,
        },
    )
}

fn arrow(from: Option<&str>, to: Option<&str>) -> Node {
    let bind = |id: Option<&str>| {
        id.map(|id| Binding {
            node_id: id.into(),
            anchor: LinePoint { x: 0.5, y: 0.5 },
        })
    };
    set_line_endpoints(
        &Node::new(
            "arrow",
            Content::Shape {
                shape: ShapeKind::Line,
                fill: "transparent".into(),
                stroke: "#000000".into(),
                stroke_width: 2.0,
                line: Some(Line {
                    end_arrow: true,
                    start_binding: bind(from),
                    end_binding: bind(to),
                    ..Line::new(LinePoint::default(), LinePoint::default())
                }),
            },
            Transform::default(),
        ),
        Vec2::new(0.0, 0.0),
        Vec2::new(10.0, 0.0),
    )
}

fn ends(index: &SceneIndex<'_>, node: &Node) -> (Vec2, Vec2) {
    let g = LineGeometry::of(node).unwrap();
    let m = index.world_matrix(node);
    (m.apply(g.start), m.apply(g.end))
}

fn close(a: Vec2, b: Vec2) -> bool {
    a.distance(b) < 1e-6
}

#[test]
fn an_end_attaches_to_the_shape_under_it_but_not_to_lines_or_ink() {
    let a = rect("a", 0.0, 0.0, 100.0, 50.0, 0.0, ShapeKind::Rectangle);
    let line = arrow(None, None);
    let nodes = vec![a, line];
    let index = SceneIndex::new(&nodes);
    let b = binding_at(&index, Vec2::new(20.0, 20.0), "arrow").unwrap();
    assert_eq!(b.node_id, "a");
    assert_eq!((b.anchor.x, b.anchor.y), (0.5, 0.5));
    assert!(
        binding_at(&index, Vec2::new(5.0, 0.0), "a").is_none(),
        "not to a line"
    );
    assert!(binding_at(&index, Vec2::new(500.0, 500.0), "arrow").is_none());
}

#[test]
fn a_bound_arrow_runs_between_outlines_with_a_gap() {
    let a = rect("a", 0.0, 0.0, 100.0, 100.0, 0.0, ShapeKind::Rectangle);
    let b = rect("b", 300.0, 0.0, 100.0, 100.0, 0.0, ShapeKind::Ellipse);
    let nodes = vec![a, b, arrow(Some("a"), Some("b"))];
    let index = SceneIndex::new(&nodes);
    let routed = route(&index, &nodes[2]);
    let (s, e) = ends(&index, &routed);
    assert!(close(s, Vec2::new(100.0 + GAP, 50.0)), "{s:?}");
    assert!(close(e, Vec2::new(300.0 - GAP, 50.0)), "{e:?}");
}

#[test]
fn a_rotated_target_is_met_at_its_rotated_outline() {
    // A square turned 45 degrees: its left corner points at the arrow.
    let target = rect("t", 300.0, 0.0, 100.0, 100.0, 45.0, ShapeKind::Rectangle);
    let a = rect("a", 0.0, 0.0, 100.0, 100.0, 0.0, ShapeKind::Rectangle);
    let nodes = vec![a, target, arrow(Some("a"), Some("t"))];
    let index = SceneIndex::new(&nodes);
    let (_, e) = ends(&index, &route(&index, &nodes[2]));
    let centre = index.world_matrix(&nodes[1]).apply(Vec2::new(50.0, 50.0));
    let corner = 50.0 * 2f64.sqrt();
    assert!(
        (centre.x - e.x - corner - GAP).abs() < 0.5,
        "{e:?} {centre:?}"
    );
}

#[test]
fn moving_a_target_re_routes_its_arrows_and_nothing_else() {
    let a = rect("a", 0.0, 0.0, 100.0, 100.0, 0.0, ShapeKind::Rectangle);
    let b = rect("b", 300.0, 0.0, 100.0, 100.0, 0.0, ShapeKind::Rectangle);
    let first = vec![a.clone(), b, arrow(Some("a"), Some("b"))];
    let routed = route(&SceneIndex::new(&first), &first[2]);
    let mut nodes = vec![first[0].clone(), first[1].clone(), routed];
    // Unchanged: nothing to do, even for the arrow itself.
    let none: BTreeSet<String> = ["arrow".to_string()].into();
    assert!(
        follow(&nodes, &none).is_empty(),
        "a routed arrow stays attached"
    );
    // Move b down 200.
    nodes[1].transform.y = 200.0;
    let ops = follow(&nodes, &["b".to_string()].into());
    assert_eq!(ops.len(), 1);
    let Operation::PutNode { node } = &ops[0] else {
        panic!("{ops:?}")
    };
    let after = vec![nodes[0].clone(), nodes[1].clone(), (**node).clone()];
    let index = SceneIndex::new(&after);
    let (_, e) = ends(&index, &after[2]);
    assert!(e.y > 150.0, "followed b down: {e:?}");
}

#[test]
fn deleting_a_target_or_dragging_the_arrow_away_lets_go() {
    let a = rect("a", 0.0, 0.0, 100.0, 100.0, 0.0, ShapeKind::Rectangle);
    let b = rect("b", 300.0, 0.0, 100.0, 100.0, 0.0, ShapeKind::Rectangle);
    let first = vec![a.clone(), b.clone(), arrow(Some("a"), Some("b"))];
    let routed = route(&SceneIndex::new(&first), &first[2]);
    // b is gone.
    let nodes = vec![a.clone(), routed.clone()];
    let ops = follow(&nodes, &["b".to_string()].into());
    let Operation::PutNode { node } = &ops[0] else {
        panic!()
    };
    let Content::Shape {
        line: Some(line), ..
    } = &node.content
    else {
        panic!()
    };
    assert!(line.end_binding.is_none() && line.start_binding.is_some());
    // The arrow alone dragged away from both.
    let mut moved = routed.clone();
    moved.transform.y += 300.0;
    let nodes = vec![a, b, moved];
    let ops = follow(&nodes, &["arrow".to_string()].into());
    let Operation::PutNode { node } = &ops[0] else {
        panic!()
    };
    let Content::Shape {
        line: Some(line), ..
    } = &node.content
    else {
        panic!()
    };
    assert!(line.start_binding.is_none() && line.end_binding.is_none());
}

#[test]
fn a_bent_line_bows_to_its_left_and_hits_along_its_curve() {
    let mut line = arrow(None, None);
    line = set_line_endpoints(&line, Vec2::new(0.0, 0.0), Vec2::new(100.0, 0.0));
    if let Content::Shape { line: Some(l), .. } = &mut line.content {
        l.bend = 20.0;
    }
    let g = LineGeometry::of(&line).unwrap();
    let mid = g.point_at(0.5);
    assert!(
        (mid.x - 50.0).abs() < 1e-9 && (mid.y + 20.0).abs() < 1e-9,
        "{mid:?}"
    );
    assert!(g.hit(Vec2::new(50.0, -20.0), 1.0), "on the curve");
    assert!(!g.hit(Vec2::new(50.0, 0.0), 1.0), "not on the chord");
    // Serialises only when set.
    let json = serde_json::to_string(&line).unwrap();
    assert!(json.contains(r#""bend":20"#));
    let straight = arrow(None, None);
    assert!(!serde_json::to_string(&straight).unwrap().contains("bend"));
    let _ = bindings::attachable(&straight);
}

#[test]
fn an_arrow_stops_at_a_diamonds_edge_not_its_box() {
    // A diamond 100 wide centred at (250, 50); an arrow from the left aims
    // at its centre and stops at the left vertex (200, 50), less the gap.
    let a = rect("a", 0.0, 0.0, 40.0, 100.0, 0.0, ShapeKind::Rectangle);
    let d = rect("d", 200.0, 0.0, 100.0, 100.0, 0.0, ShapeKind::Diamond);
    let nodes = vec![a, d, arrow(Some("a"), Some("d"))];
    let index = SceneIndex::new(&nodes);
    let routed = route(&index, &nodes[2]);
    let (start, end) = ends(&index, &routed);
    assert!(close(start, Vec2::new(40.0 + GAP, 50.0)), "{start:?}");
    assert!(close(end, Vec2::new(200.0 - GAP, 50.0)), "{end:?}");
    // Coming in at a slant, it meets a sloped side inside the box.
    let s = rect("s", 0.0, 0.0, 10.0, 10.0, 0.0, ShapeKind::Rectangle);
    let tri = rect("t", 200.0, 200.0, 100.0, 100.0, 0.0, ShapeKind::Triangle);
    let slant = arrow(Some("s"), Some("t"));
    let nodes = vec![s, tri, slant];
    let index = SceneIndex::new(&nodes);
    let (_, end) = ends(&index, &route(&index, &nodes[2]));
    assert!(end.x > 200.0 + GAP && end.y > 200.0, "{end:?}");
    assert!(!bindings::attachable(&nodes[2]), "lines still never attach");
}

#[test]
fn moving_a_group_re_routes_arrows_to_its_children() {
    let a = rect("a", 0.0, 0.0, 100.0, 100.0, 0.0, ShapeKind::Rectangle);
    let g = Node::new(
        "g",
        Content::Group,
        Transform {
            x: 300.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
            rotation: 0.0,
        },
    );
    let mut b = rect("b", 0.0, 0.0, 100.0, 100.0, 0.0, ShapeKind::Rectangle);
    b.parent_id = Some("g".into());
    let first = vec![a, g, b, arrow(Some("a"), Some("b"))];
    let routed = route(&SceneIndex::new(&first), &first[3]);
    let mut nodes = first.clone();
    nodes[3] = routed;
    // Only the group's record changes when the group moves.
    nodes[1].transform.y = 200.0;
    let ops = follow(&nodes, &["g".to_string()].into());
    let Some(Operation::PutNode { node }) = ops.first() else {
        panic!("{ops:?}")
    };
    nodes[3] = (**node).clone();
    let index = SceneIndex::new(&nodes);
    let (_, e) = ends(&index, &nodes[3]);
    assert!(e.y > 150.0, "followed b down with its group: {e:?}");
}
