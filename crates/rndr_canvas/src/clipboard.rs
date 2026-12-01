//! Copying nodes between documents as text.
//!
//! [`copy`] writes the selected nodes, their descendants and the arrows
//! among them as tagged JSON that any clipboard can carry; [`parse`] reads it
//! back, and [`paste`] gives the nodes fresh ids so they can be added to any
//! document. Copied roots are placed in scene coordinates, so a node copied
//! out of a frame pastes where it was drawn. An arrow keeps an attachment
//! only when the node it is attached to was copied with it.
//!
//! Image nodes carry their `asset_id`; pasting one into a document that does
//! not hold that asset leaves it unresolved, as a missing image does.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::geometry::{descendants, local_matrix, Rect, SceneIndex};
use crate::schema::{Content, Node};

/// Tag in the copied JSON that marks it as canvas nodes.
pub const FORMAT: &str = "rndr-canvas/nodes@1";

#[derive(Serialize, Deserialize)]
struct Payload {
    format: String,
    nodes: Vec<Node>,
}

/// The selection roots among `selection`, with their descendants, as
/// clipboard text in paint order. `None` when nothing is selected.
pub fn copy(nodes: &[Node], selection: &[String]) -> Option<String> {
    let index = SceneIndex::new(nodes);
    let roots: Vec<&Node> = index.selection_roots(selection);
    if roots.is_empty() {
        return None;
    }
    let root_ids: Vec<&str> = roots.iter().map(|n| n.id.as_str()).collect();
    let copied = descendants(nodes, root_ids.iter().copied());
    let out: Vec<Node> = nodes
        .iter()
        .filter(|n| copied.contains(&n.id))
        .map(|n| {
            if root_ids.contains(&n.id.as_str()) {
                in_scene(&index, n)
            } else {
                n.clone()
            }
        })
        .collect();
    serde_json::to_string(&Payload {
        format: FORMAT.into(),
        nodes: out,
    })
    .ok()
}

/// `node` moved out of its parent, keeping where it is drawn.
fn in_scene(index: &SceneIndex<'_>, node: &Node) -> Node {
    let mut out = node.clone();
    if node.parent_id.is_none() {
        return out;
    }
    let m = index.world_matrix(node);
    out.parent_id = None;
    out.transform.rotation = m.rotation();
    out.transform.x = 0.0;
    out.transform.y = 0.0;
    let origin = local_matrix(&out.transform).0;
    out.transform.x = m.0[4] - origin[4];
    out.transform.y = m.0[5] - origin[5];
    out
}

/// The nodes in clipboard text written by [`copy`], or `None` for any other
/// text.
pub fn parse(text: &str) -> Option<Vec<Node>> {
    let text = text.trim_start();
    if !text.starts_with('{') {
        return None;
    }
    let payload: Payload = serde_json::from_str(text).ok()?;
    (payload.format == FORMAT && !payload.nodes.is_empty()).then_some(payload.nodes)
}

/// Scene bounds of the copied roots.
pub fn bounds(nodes: &[Node]) -> Option<Rect> {
    let index = SceneIndex::new(nodes);
    nodes
        .iter()
        .filter(|n| n.parent_id.is_none())
        .map(|n| index.bounds(n))
        .reduce(|a, b| a.union(b))
}

/// Parsed nodes ready to add: each gets an id from `new_id`, the roots move
/// by `(dx, dy)`, and parents and arrow attachments follow the new ids. An
/// attachment to a node that was not copied is dropped. Returns the nodes in
/// paint order and the ids of the roots.
pub fn paste(
    nodes: &[Node],
    mut new_id: impl FnMut(&Node) -> String,
    dx: f64,
    dy: f64,
) -> (Vec<Node>, Vec<String>) {
    let renamed: BTreeMap<&str, String> =
        nodes.iter().map(|n| (n.id.as_str(), new_id(n))).collect();
    let mut roots = Vec::new();
    let out = nodes
        .iter()
        .map(|n| {
            let mut node = n.clone();
            node.id = renamed[n.id.as_str()].clone();
            node.locked = false;
            node.parent_id = n.parent_id.as_deref().and_then(|p| renamed.get(p)).cloned();
            if node.parent_id.is_none() {
                node.transform.x += dx;
                node.transform.y += dy;
                roots.push(node.id.clone());
            }
            if let Content::Shape {
                line: Some(line), ..
            } = &mut node.content
            {
                for binding in [&mut line.start_binding, &mut line.end_binding] {
                    *binding = binding.take().and_then(|mut b| {
                        b.node_id = renamed.get(b.node_id.as_str())?.clone();
                        Some(b)
                    });
                }
            }
            node
        })
        .collect();
    (out, roots)
}
