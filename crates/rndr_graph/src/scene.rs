//! Geometry for a laid-out graph: where edges curve, what is under a point,
//! and how much room the whole takes. Content coordinates throughout.

use crate::layout::ForceLayout;
use crate::model::{Bend, Graph, Node, Shape};

/// The control point of the quadratic curve from `from` to `to`, bowed by
/// `bend` to the right of its direction as seen on screen (y down), so two
/// edges running opposite ways between a pair part rather than overlap.
pub fn edge_control(from: [f64; 2], to: [f64; 2], bend: Bend) -> [f64; 2] {
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    let len = dx.hypot(dy).max(1.0);
    let curve = match bend {
        Bend::Fixed(d) => d,
        Bend::Proportional { ratio, max } => (len * ratio).min(max),
    };
    [
        (from[0] + to[0]) / 2.0 - dy / len * curve,
        (from[1] + to[1]) / 2.0 + dx / len * curve,
    ]
}

/// The outline of `shape` around `center` at `radius`, as a closed polygon,
/// or `None` for a circle.
pub fn shape_points(shape: Shape, center: [f64; 2], radius: f64) -> Option<Vec<[f64; 2]>> {
    let [x, y] = center;
    match shape {
        Shape::Circle | Shape::RoundedSquare => None,
        Shape::Diamond => {
            let r = radius * 1.1;
            Some(vec![[x, y - r], [x + r, y], [x, y + r], [x - r, y]])
        }
        Shape::Hexagon => Some(
            (0..6)
                .map(|i| {
                    let a = std::f64::consts::FRAC_PI_3 * f64::from(i);
                    [x + radius * a.cos(), y + radius * a.sin()]
                })
                .collect(),
        ),
    }
}

/// The topmost node whose radius, grown by `tolerance`, covers `point`.
pub fn hit<'a>(
    graph: &'a Graph,
    layout: &ForceLayout,
    point: [f64; 2],
    tolerance: f64,
) -> Option<&'a Node> {
    graph.nodes.iter().rev().find(|n| {
        layout
            .position(&n.id)
            .is_some_and(|[x, y]| (point[0] - x).hypot(point[1] - y) <= n.radius + tolerance)
    })
}

/// The box around every node, radii included: `[x, y, width, height]`.
/// `None` for an empty graph.
pub fn bounds(graph: &Graph, layout: &ForceLayout) -> Option<[f64; 4]> {
    let mut out: Option<[f64; 4]> = None;
    for n in &graph.nodes {
        let Some([x, y]) = layout.position(&n.id) else {
            continue;
        };
        let (x0, y0, x1, y1) = (x - n.radius, y - n.radius, x + n.radius, y + n.radius);
        out = Some(match out {
            None => [x0, y0, x1, y1],
            Some([a, b, c, d]) => [a.min(x0), b.min(y0), c.max(x1), d.max(y1)],
        });
    }
    out.map(|[x0, y0, x1, y1]| [x0, y0, x1 - x0, y1 - y0])
}
