//! The graph for the keyboard and assistive technology: nodes published as
//! list items, arrow keys moving by direction, the selected node as the
//! focused one, and activation by key or assistive Click.
use rndr_core::{
    access_tree, try_apply_access, AccessCommand, AccessCommandResult, AccessOverlay, AccessRole,
    Color, Focus, Input, KeyEvent, KeyNavigation, Layout, Modifiers, NamedKey, Rect, SurfaceSlot,
    World,
};
use rndr_graph::{view, Graph, GraphView, Node, NodeStyle, Shape};

const SLOT: u64 = 4;

fn node(id: &str, at: [f64; 2]) -> Node {
    Node {
        id: id.into(),
        label: id.to_uppercase(),
        shape: Shape::Circle,
        radius: 10.0,
        mass: 1.0,
        style: NodeStyle {
            fill: Color::WHITE,
            stroke: Color::BLACK,
            glow: Color::WHITE,
        },
        seed: Some(at),
    }
}

/// A plus sign of nodes around "mid", far enough apart to keep their
/// directions over a few layout steps.
fn world() -> (World, rndr_core::Entity) {
    let mut world = World::new();
    let slot = world.spawn((Layout::column(), SurfaceSlot { id: SLOT }));
    world.insert(
        slot,
        Rect {
            x: 0.0,
            y: 0.0,
            w: 800.0,
            h: 600.0,
        },
    );
    let graph = Graph {
        nodes: vec![
            node("mid", [400.0, 300.0]),
            node("left", [200.0, 300.0]),
            node("right", [600.0, 300.0]),
            node("up", [400.0, 100.0]),
            node("down", [400.0, 500.0]),
        ],
        edges: Vec::new(),
    };
    view::install(&mut world, GraphView::new(graph, SLOT));
    world.insert_resource(Input::default());
    view::update(&mut world);
    (world, slot)
}

fn press(world: &mut World, slot: rndr_core::Entity, key: NamedKey) -> bool {
    let handler = world.get::<KeyNavigation>(slot).unwrap().0;
    let handled = handler(world, slot, &KeyEvent::named(key, Modifiers::default()));
    view::update(world);
    handled
}

fn selected(world: &World) -> Option<String> {
    world.resource::<GraphView>().unwrap().selected.clone()
}

#[test]
fn nodes_are_published_as_list_items_under_a_named_group() {
    let (world, slot) = world();
    let overlay = world.get::<AccessOverlay>(slot).unwrap();
    assert_eq!(overlay.nodes.len(), 5);
    assert!(overlay.nodes.iter().all(|n| n.role == AccessRole::ListItem));
    assert_eq!(overlay.nodes[1].name, "LEFT, 0 connections");
    let b = overlay.nodes[0].bounds;
    assert!((b.x + b.w / 2.0 - 400.0).abs() < 30.0 && b.w > 0.0, "{b:?}");
    let tree = access_tree(&world);
    let group = tree
        .nodes
        .iter()
        .find(|n| n.id == rndr_core::access_id(slot))
        .unwrap();
    assert_eq!(group.name, "Graph");
    assert!(group.focusable);
    assert_eq!(group.children.len(), 5);
}

#[test]
fn arrow_keys_move_by_direction_and_selection_follows() {
    let (mut world, slot) = world();
    assert!(press(&mut world, slot, NamedKey::ArrowRight));
    assert_eq!(
        selected(&world).as_deref(),
        Some("mid"),
        "starts in the middle"
    );
    for (key, to) in [
        (NamedKey::ArrowRight, "right"),
        (NamedKey::ArrowLeft, "mid"),
        (NamedKey::ArrowUp, "up"),
        (NamedKey::ArrowDown, "mid"),
        (NamedKey::ArrowDown, "down"),
    ] {
        assert!(press(&mut world, slot, key));
        assert_eq!(selected(&world).as_deref(), Some(to), "{key:?}");
    }
    assert!(press(&mut world, slot, NamedKey::ArrowDown));
    assert_eq!(
        selected(&world).as_deref(),
        Some("down"),
        "nothing further stays put"
    );
    assert!(press(&mut world, slot, NamedKey::Home));
    assert_eq!(selected(&world).as_deref(), Some("mid"));
    assert!(press(&mut world, slot, NamedKey::End));
    assert_eq!(selected(&world).as_deref(), Some("down"));
    assert!(press(&mut world, slot, NamedKey::Escape));
    assert_eq!(selected(&world), None);
    assert!(
        !press(&mut world, slot, NamedKey::Escape),
        "nothing to clear"
    );
    assert!(
        !press(&mut world, slot, NamedKey::Tab),
        "Tab leaves the graph"
    );
}

#[test]
fn the_selected_node_is_focused_while_the_graph_has_focus() {
    let (mut world, slot) = world();
    world.insert_resource(Focus { entity: Some(slot) });
    press(&mut world, slot, NamedKey::ArrowLeft);
    let id = world
        .get::<AccessOverlay>(slot)
        .unwrap()
        .nodes
        .iter()
        .find(|n| n.name.starts_with("MID"))
        .unwrap()
        .id;
    let focused: Vec<u64> = access_tree(&world)
        .nodes
        .iter()
        .filter(|n| n.focused)
        .map(|n| n.id)
        .collect();
    assert_eq!(focused, [id]);
}

#[test]
fn enter_and_an_assistive_click_activate() {
    let (mut world, slot) = world();
    assert!(
        !press(&mut world, slot, NamedKey::Enter),
        "nothing selected"
    );
    press(&mut world, slot, NamedKey::ArrowUp);
    assert!(press(&mut world, slot, NamedKey::Enter));
    let take = |world: &mut World| world.resource_mut::<GraphView>().unwrap().take_activated();
    assert_eq!(take(&mut world), ["mid"]);
    let right = world
        .get::<AccessOverlay>(slot)
        .unwrap()
        .nodes
        .iter()
        .find(|n| n.name.starts_with("RIGHT"))
        .unwrap()
        .id;
    let click = AccessCommand::ActivateOverlay {
        entity: slot,
        node: right,
    };
    assert_eq!(
        try_apply_access(&mut world, click.clone()),
        AccessCommandResult::Applied
    );
    assert_eq!(take(&mut world), ["right"]);
    assert_eq!(selected(&world).as_deref(), Some("right"));
    // Gone from the graph, its id is retired rather than reused.
    let v = world.resource_mut::<GraphView>().unwrap();
    let mut g = v.graph().clone();
    g.nodes.retain(|n| n.id != "right");
    v.set_graph(g);
    view::update(&mut world);
    assert_eq!(
        try_apply_access(&mut world, click),
        AccessCommandResult::Rejected
    );
}
