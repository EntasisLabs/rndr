//! Graph geometry: edge curves, hit testing, bounds and neighborhoods.
use rndr_core::Color;
use rndr_graph::scene::{bounds, edge_control, hit, shape_points};
use rndr_graph::{Bend, Edge, EdgeStyle, ForceLayout, Graph, Node, NodeStyle, Shape};

fn node(id: &str, at: [f64; 2], radius: f64) -> Node {
    Node {
        id: id.into(),
        label: id.to_uppercase(),
        shape: Shape::Circle,
        radius,
        mass: 1.0,
        style: NodeStyle {
            fill: Color::WHITE,
            stroke: Color::BLACK,
            glow: Color::WHITE,
        },
        seed: Some(at),
    }
}

fn edge(from: &str, to: &str) -> Edge {
    Edge {
        from: from.into(),
        to: to.into(),
        distance: 80.0,
        strength: 0.3,
        while_dragging: 1.0,
        style: EdgeStyle {
            color: Color::WHITE,
            width: 1.0,
            dash: Vec::new(),
            bend: Bend::Fixed(0.0),
        },
    }
}

fn laid_out(graph: &Graph) -> ForceLayout {
    let mut layout = ForceLayout::new();
    layout.set_graph(&graph.layout_nodes(), &graph.layout_links(), [800.0, 600.0]);
    layout
}

#[test]
fn an_edge_bows_to_its_right_by_a_fixed_or_proportional_amount() {
    let (a, b) = ([0.0, 0.0], [100.0, 0.0]);
    assert_eq!(edge_control(a, b, Bend::Fixed(0.0)), [50.0, 0.0]);
    // Heading right on screen (y down), its right-hand side is below.
    assert_eq!(edge_control(a, b, Bend::Fixed(8.0)), [50.0, 8.0]);
    let bend = Bend::Proportional {
        ratio: 0.18,
        max: 36.0,
    };
    assert!((edge_control(a, b, bend)[1] - 18.0).abs() < 1e-9);
    assert_eq!(edge_control(a, [1000.0, 0.0], bend)[1], 36.0, "capped");
    // Reversed, it bows the other way, so a pair of opposite edges part.
    assert_eq!(edge_control(b, a, Bend::Fixed(8.0)), [50.0, -8.0]);
}

#[test]
fn shapes_outline_around_their_center() {
    assert!(shape_points(Shape::Circle, [0.0, 0.0], 10.0).is_none());
    let hex = shape_points(Shape::Hexagon, [5.0, 5.0], 10.0).unwrap();
    assert_eq!(hex.len(), 6);
    for [x, y] in hex {
        assert!(((x - 5.0).hypot(y - 5.0) - 10.0).abs() < 1e-9);
    }
    assert_eq!(
        shape_points(Shape::Diamond, [0.0, 0.0], 10.0)
            .unwrap()
            .len(),
        4
    );
}

#[test]
fn the_topmost_node_under_a_point_is_hit() {
    let graph = Graph {
        nodes: vec![
            node("under", [100.0, 100.0], 12.0),
            node("over", [110.0, 100.0], 12.0),
        ],
        edges: Vec::new(),
    };
    let layout = laid_out(&graph);
    assert_eq!(
        hit(&graph, &layout, [106.0, 100.0], 0.0).map(|n| n.id.as_str()),
        Some("over")
    );
    assert_eq!(
        hit(&graph, &layout, [90.0, 100.0], 0.0).map(|n| n.id.as_str()),
        Some("under")
    );
    assert!(hit(&graph, &layout, [100.0, 116.0], 0.0).is_none());
    assert!(
        hit(&graph, &layout, [100.0, 116.0], 5.0).is_some(),
        "within the slop"
    );
}

#[test]
fn bounds_take_in_every_radius() {
    let graph = Graph {
        nodes: vec![node("a", [0.0, 0.0], 10.0), node("b", [100.0, 50.0], 5.0)],
        edges: Vec::new(),
    };
    assert_eq!(
        bounds(&graph, &laid_out(&graph)),
        Some([-10.0, -10.0, 115.0, 65.0])
    );
    assert_eq!(bounds(&Graph::default(), &ForceLayout::new()), None);
}

#[test]
fn a_neighborhood_is_the_node_and_its_edges_ends() {
    let graph = Graph {
        nodes: ["a", "b", "c", "d"]
            .map(|id| node(id, [0.0, 0.0], 4.0))
            .to_vec(),
        edges: vec![edge("a", "b"), edge("c", "a"), edge("c", "d")],
    };
    let n: Vec<String> = graph.neighborhood("a").into_iter().collect();
    assert_eq!(n, ["a", "b", "c"]);
    assert_eq!(graph.layout_links().len(), 3);
    assert_eq!(graph.node("d").map(|n| n.label.as_str()), Some("D"));
}
