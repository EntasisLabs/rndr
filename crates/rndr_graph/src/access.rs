//! The graph for assistive technology and the keyboard: the slot is a
//! focusable group whose nodes are published as list items, the selected
//! node is its active descendant, arrow keys move between nodes by
//! direction, and Enter, Space or an assistive Click activate.

use crate::view::GraphView;
use rndr_core::{
    AccessCommandResult, AccessNode, AccessOverlay, AccessOverlayActivate, AccessRole, Entity,
    Focusable, KeyEvent, KeyNavigation, LogicalKey, NamedKey, Rect, Semantics, World,
};
use rndr_paint::pan_zoom;

/// Publishes the nodes on the slot entity and makes it focusable. Runs at
/// the end of each update.
pub(crate) fn publish(world: &mut World) {
    let Some((slot, name)) = world
        .resource::<GraphView>()
        .map(|v| (v.slot, v.access_name.clone()))
    else {
        return;
    };
    let Some(owner) = pan_zoom::slot_entity(world, slot) else {
        return;
    };
    let Some(rect) = world.get::<Rect>(owner).copied() else {
        return;
    };
    if !world.has::<Focusable>(owner) {
        world.insert(owner, Focusable);
        world.insert(owner, KeyNavigation(keys));
        world.insert(owner, AccessOverlayActivate(activate));
    }
    if world
        .get::<Semantics>(owner)
        .is_none_or(|s| s.name.as_deref() != Some(name.as_str()))
    {
        world.insert(
            owner,
            Semantics {
                name: Some(name),
                ..Semantics::default()
            },
        );
    }
    // Ids for nodes new to the view; a node that left keeps none, so a
    // queued activation for it is refused rather than retargeted.
    let missing: Vec<String> = world
        .resource::<GraphView>()
        .map(|v| {
            v.graph()
                .nodes
                .iter()
                .filter(|n| !v.access_ids.contains_key(&n.id))
                .map(|n| n.id.clone())
                .collect()
        })
        .unwrap_or_default();
    let fresh: Vec<(String, u64)> = missing
        .into_iter()
        .map(|id| (id, rndr_core::allocate_access_overlay_id(world)))
        .collect();
    let Some(view) = world.resource_mut::<GraphView>() else {
        return;
    };
    view.access_ids.extend(fresh);
    let present: std::collections::HashSet<String> =
        view.graph().nodes.iter().map(|n| n.id.clone()).collect();
    view.access_ids.retain(|id, _| present.contains(id));
    let view = &*view;
    let graph = view.graph();
    let camera = view.camera;
    let nodes: Vec<AccessNode> = graph
        .nodes
        .iter()
        .filter_map(|n| {
            let id = *view.access_ids.get(&n.id)?;
            let at = camera.content_to_view(view.layout().position(&n.id)?);
            let r = n.radius * camera.zoom;
            let links = graph
                .edges
                .iter()
                .filter(|e| e.from == n.id || e.to == n.id)
                .count();
            let selected = view.selected.as_deref() == Some(n.id.as_str());
            Some(AccessNode {
                id,
                role: AccessRole::ListItem,
                name: match links {
                    1 => format!("{}, 1 connection", n.label),
                    k => format!("{}, {k} connections", n.label),
                },
                value: String::new(),
                bounds: Rect {
                    x: rect.x + (at[0] - r) as f32,
                    y: rect.y + (at[1] - r) as f32,
                    w: (r * 2.0) as f32,
                    h: (r * 2.0) as f32,
                },
                children: Vec::new(),
                focusable: true,
                focused: selected,
                selected,
                enabled: true,
                expanded: None,
                level: None,
            })
        })
        .collect();
    world.insert(owner, AccessOverlay { nodes });
}

/// An assistive Click on a published node.
fn activate(world: &mut World, _owner: Entity, id: u64) -> AccessCommandResult {
    let Some(view) = world.resource_mut::<GraphView>() else {
        return AccessCommandResult::Rejected;
    };
    let Some(node) = view
        .access_ids
        .iter()
        .find(|(_, &v)| v == id)
        .map(|(k, _)| k.clone())
    else {
        return AccessCommandResult::Rejected;
    };
    view.selected = Some(node.clone());
    view.activated.push(node);
    AccessCommandResult::Applied
}

/// Keys while the graph has focus. Returns whether the key was the graph's.
fn keys(world: &mut World, _owner: Entity, event: &KeyEvent) -> bool {
    if event.released {
        return false;
    }
    let Some(view) = world.resource_mut::<GraphView>() else {
        return false;
    };
    let direction = match &event.logical {
        LogicalKey::Named(NamedKey::ArrowLeft) => Some([-1.0, 0.0]),
        LogicalKey::Named(NamedKey::ArrowRight) => Some([1.0, 0.0]),
        LogicalKey::Named(NamedKey::ArrowUp) => Some([0.0, -1.0]),
        LogicalKey::Named(NamedKey::ArrowDown) => Some([0.0, 1.0]),
        _ => None,
    };
    let to = match (&event.logical, direction) {
        (_, Some(d)) => match view.selected.clone() {
            Some(from) => toward(view, &from, d).or(Some(from)),
            None => start(view),
        },
        (LogicalKey::Named(NamedKey::Home), _) => view.graph().nodes.first().map(|n| n.id.clone()),
        (LogicalKey::Named(NamedKey::End), _) => view.graph().nodes.last().map(|n| n.id.clone()),
        (LogicalKey::Named(NamedKey::Enter | NamedKey::Space), _) => {
            let Some(id) = view.selected.clone() else {
                return false;
            };
            if !event.repeat {
                view.activated.push(id);
            }
            return true;
        }
        (LogicalKey::Named(NamedKey::Escape), _) => {
            return view.selected.take().is_some();
        }
        _ => return false,
    };
    if let Some(id) = to {
        view.selected = Some(id.clone());
        view.reveal_if_hidden(&id);
    }
    true
}

/// Where the keyboard starts: the node nearest the middle of the view.
fn start(view: &GraphView) -> Option<String> {
    let middle = view
        .camera
        .view_to_content([view.size[0] / 2.0, view.size[1] / 2.0]);
    view.graph()
        .nodes
        .iter()
        .filter_map(|n| {
            let [x, y] = view.layout().position(&n.id)?;
            Some((n.id.clone(), (x - middle[0]).hypot(y - middle[1])))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}

/// The nearest node from `from` within about 60° of `d`, preferring ones
/// straight ahead over ones off to the side.
fn toward(view: &GraphView, from: &str, d: [f64; 2]) -> Option<String> {
    let [fx, fy] = view.layout().position(from)?;
    view.graph()
        .nodes
        .iter()
        .filter(|n| n.id != from)
        .filter_map(|n| {
            let [x, y] = view.layout().position(&n.id)?;
            let (dx, dy) = (x - fx, y - fy);
            let ahead = dx * d[0] + dy * d[1];
            let side = (dx * d[1] - dy * d[0]).abs();
            (ahead > 0.0 && side <= ahead * 1.75).then(|| (n.id.clone(), ahead + side * 2.0))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}
