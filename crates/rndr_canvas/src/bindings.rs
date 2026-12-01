//! Arrows attached to nodes.
//!
//! An arrow end with a [`Binding`] aims at a point inside another node
//! (its centre by default) and stops just outside that node's outline, so
//! the arrow keeps pointing at it as it moves, resizes or rotates.
//! [`binding_at`] finds what an end dropped at a point attaches to,
//! [`route`] places a bound arrow, and [`follow`] returns the operations
//! that keep every bound arrow in place after an edit, to save in the same
//! transaction.
use std::collections::BTreeSet;

use crate::geometry::{set_line_endpoints, LineGeometry, SceneIndex, Vec2};
use crate::ops::Operation;
use crate::schema::{Binding, Content, LinePoint, Node, ShapeKind};

/// Gap between an attached end and its node's outline, in scene points.
pub const GAP: f64 = 6.0;

/// Whether arrows may attach to `node`: shapes other than lines, text,
/// images and frames.
pub fn attachable(node: &Node) -> bool {
    node.visible
        && match &node.content {
            Content::Shape { shape, .. } => *shape != ShapeKind::Line,
            Content::Text { .. } | Content::Image { .. } | Content::Frame { .. } => true,
            Content::Ink { .. } | Content::Group => false,
        }
}

/// The topmost attachable node under `point` (scene coordinates), other
/// than `except`, as a binding to its centre.
pub fn binding_at(index: &SceneIndex<'_>, point: Vec2, except: &str) -> Option<Binding> {
    index
        .nodes()
        .iter()
        .rev()
        .filter(|n| n.id != except && attachable(n))
        .find(|n| index.bounds(n).contains(point) && inside(index, n, point))
        .map(|n| Binding {
            node_id: n.id.clone(),
            anchor: LinePoint { x: 0.5, y: 0.5 },
        })
}

/// `point` (scene) lies inside `node`'s outline, rotation included.
fn inside(index: &SceneIndex<'_>, node: &Node, point: Vec2) -> bool {
    let local = index.world_matrix(node).inverse().apply(point);
    let (w, h) = index.dimensions(node);
    if let Content::Shape { shape, .. } = &node.content {
        if let Some(poly) = crate::geometry::shape_polygon(*shape, w, h) {
            return crate::geometry::in_polygon(&poly, local);
        }
    }
    if ellipse(node) {
        let (dx, dy) = (
            (local.x - w / 2.0) / (w / 2.0),
            (local.y - h / 2.0) / (h / 2.0),
        );
        dx * dx + dy * dy <= 1.0
    } else {
        local.x >= 0.0 && local.y >= 0.0 && local.x <= w && local.y <= h
    }
}

fn ellipse(node: &Node) -> bool {
    matches!(
        node.content,
        Content::Shape {
            shape: ShapeKind::Ellipse,
            ..
        }
    )
}

/// Where a binding aims, in scene coordinates.
fn aim<'a>(index: &SceneIndex<'a>, binding: &Binding) -> Option<(Vec2, &'a Node)> {
    let node = index.get(&binding.node_id)?;
    let (w, h) = index.dimensions(node);
    let local = Vec2::new(binding.anchor.x * w, binding.anchor.y * h);
    Some((index.world_matrix(node).apply(local), node))
}

/// The point where the segment from `from` toward `to` (both scene) first
/// meets `node`'s outline, pulled back `GAP` toward `from`. `None` when
/// `from` is inside the node.
fn edge(index: &SceneIndex<'_>, node: &Node, from: Vec2, to: Vec2) -> Option<Vec2> {
    let m = index.world_matrix(node);
    let inv = m.inverse();
    let (a, b) = (inv.apply(from), inv.apply(to));
    let (w, h) = index.dimensions(node);
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let polygon = match &node.content {
        Content::Shape { shape, .. } => crate::geometry::shape_polygon(*shape, w, h),
        _ => None,
    };
    // Smallest t in 0..=1 where a + t·d meets the outline from outside.
    let t = if let Some(poly) = polygon {
        if crate::geometry::in_polygon(&poly, a) {
            return None;
        }
        let mut best: Option<f64> = None;
        for i in 0..poly.len() {
            let (p, q) = (poly[i], poly[(i + 1) % poly.len()]);
            let (ex, ey) = (q.x - p.x, q.y - p.y);
            let denom = dx * ey - dy * ex;
            if denom.abs() < 1e-12 {
                continue;
            }
            let t = ((p.x - a.x) * ey - (p.y - a.y) * ex) / denom;
            let u = ((p.x - a.x) * dy - (p.y - a.y) * dx) / denom;
            if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) {
                best = Some(best.map_or(t, |b: f64| b.min(t)));
            }
        }
        best?
    } else if ellipse(node) {
        let (rx, ry) = (w / 2.0, h / 2.0);
        if rx <= 0.0 || ry <= 0.0 {
            return None;
        }
        let (ox, oy) = ((a.x - rx) / rx, (a.y - ry) / ry);
        let (ex, ey) = (dx / rx, dy / ry);
        let qa = ex * ex + ey * ey;
        let qb = 2.0 * (ox * ex + oy * ey);
        let qc = ox * ox + oy * oy - 1.0;
        if qc <= 0.0 || qa <= 0.0 {
            return None;
        }
        let disc = qb * qb - 4.0 * qa * qc;
        if disc < 0.0 {
            return None;
        }
        (-qb - disc.sqrt()) / (2.0 * qa)
    } else {
        if a.x >= 0.0 && a.y >= 0.0 && a.x <= w && a.y <= h {
            return None;
        }
        // Slab test against the box.
        let mut lo: f64 = 0.0;
        let mut hi: f64 = 1.0;
        for (p, d, max) in [(a.x, dx, w), (a.y, dy, h)] {
            if d.abs() < 1e-12 {
                if p < 0.0 || p > max {
                    return None;
                }
            } else {
                let (t0, t1) = ((0.0 - p) / d, (max - p) / d);
                lo = lo.max(t0.min(t1));
                hi = hi.min(t0.max(t1));
            }
        }
        if lo > hi {
            return None;
        }
        lo
    };
    if !(0.0..=1.0).contains(&t) {
        return None;
    }
    let hit = m.apply(Vec2::new(a.x + dx * t, a.y + dy * t));
    let back = from.distance(hit);
    if back <= GAP {
        return Some(hit);
    }
    let k = GAP / back;
    Some(Vec2::new(
        hit.x + (from.x - hit.x) * k,
        hit.y + (from.y - hit.y) * k,
    ))
}

/// `arrow` placed by its bindings: each attached end moved to just outside
/// its node, on the way to the binding's anchor. Unattached ends stay.
/// Returns the arrow unchanged when it has no attachments it can resolve.
pub fn route(index: &SceneIndex<'_>, arrow: &Node) -> Node {
    let (
        Some(geometry),
        Content::Shape {
            line: Some(line), ..
        },
    ) = (LineGeometry::of(arrow), &arrow.content)
    else {
        return arrow.clone();
    };
    // Current ends in scene coordinates.
    let to_scene = index.world_matrix(arrow);
    let mut start = to_scene.apply(geometry.start);
    let mut end = to_scene.apply(geometry.end);
    let start_aim = line.start_binding.as_ref().and_then(|b| aim(index, b));
    let end_aim = line.end_binding.as_ref().and_then(|b| aim(index, b));
    if start_aim.is_none() && end_aim.is_none() {
        return arrow.clone();
    }
    if let Some((a, _)) = start_aim {
        start = a;
    }
    if let Some((a, _)) = end_aim {
        end = a;
    }
    // Each attached end stops at its node's outline, coming from the other
    // end's aim.
    let (aimed_start, aimed_end) = (start, end);
    if let Some((_, node)) = start_aim {
        if let Some(p) = edge(index, node, aimed_end, aimed_start) {
            start = p;
        }
    }
    if let Some((_, node)) = end_aim {
        if let Some(p) = edge(index, node, aimed_start, aimed_end) {
            end = p;
        }
    }
    // Back into the arrow's parent space.
    let parent = index.parent_matrix(arrow).inverse();
    set_line_endpoints(arrow, parent.apply(start), parent.apply(end))
}

/// Operations that keep bound arrows attached after `nodes` changed:
/// arrows bound to a node in `changed` are re-routed, and attachments to
/// nodes that no longer exist are dropped. An arrow in `changed` itself
/// that was moved without the nodes it is attached to lets go of them.
/// Arrows bound to a node inside a changed group or frame are re-routed too.
pub fn follow(nodes: &[Node], changed: &BTreeSet<String>) -> Vec<Operation> {
    let index = SceneIndex::new(nodes);
    // Nodes whose place in the world changed, children of a moved group
    // included even though their own records did not.
    let moved: BTreeSet<&str> = nodes
        .iter()
        .filter(|n| {
            changed.contains(&n.id) || index.ancestors(n).iter().any(|a| changed.contains(&a.id))
        })
        .map(|n| n.id.as_str())
        .collect();
    let mut ops = Vec::new();
    for node in nodes {
        let Content::Shape {
            line: Some(line), ..
        } = &node.content
        else {
            continue;
        };
        if line.start_binding.is_none() && line.end_binding.is_none() {
            continue;
        }
        // An arrow edited on its own, away from where its attachments put
        // it (dragged off), lets go of nodes that did not move with it.
        let displaced = changed.contains(&node.id) && {
            let routed = route(&index, node);
            match (LineGeometry::of(&routed), LineGeometry::of(node)) {
                (Some(r), Some(n)) => {
                    let (rm, nm) = (index.world_matrix(&routed), index.world_matrix(node));
                    rm.apply(r.start).distance(nm.apply(n.start)) > 0.01
                        || rm.apply(r.end).distance(nm.apply(n.end)) > 0.01
                }
                _ => false,
            }
        };
        let mut next = node.clone();
        let mut touched = false;
        if let Content::Shape { line: Some(l), .. } = &mut next.content {
            for b in [&mut l.start_binding, &mut l.end_binding] {
                let keep = b.as_ref().is_some_and(|b| {
                    index.get(&b.node_id).is_some() && (!displaced || changed.contains(&b.node_id))
                });
                if b.is_some() && !keep {
                    *b = None;
                    touched = true;
                }
            }
        }
        let bound_moved = [&line.start_binding, &line.end_binding]
            .into_iter()
            .flatten()
            .any(|b| moved.contains(b.node_id.as_str()));
        if (bound_moved && !displaced) || touched {
            let routed = route(&index, &next);
            if routed != *node {
                ops.push(Operation::put(routed));
            }
        }
    }
    ops
}
