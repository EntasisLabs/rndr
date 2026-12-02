//! Synthetic overlay nodes: which roles activate, and an item focused inside
//! a focused owner taking the platform focus as its active descendant.
use rndr_core::*;

fn activate(world: &mut World, owner: Entity, id: u64) -> AccessCommandResult {
    world.insert_resource(Activated(owner, id));
    AccessCommandResult::Applied
}

struct Activated(Entity, u64);

fn item(id: u64, role: AccessRole, value: &str) -> AccessNode {
    AccessNode {
        id,
        role,
        name: format!("item {id}"),
        value: value.into(),
        bounds: Rect {
            x: 0.0,
            y: 0.0,
            w: 10.0,
            h: 10.0,
        },
        children: vec![],
        focusable: true,
        focused: false,
        selected: false,
        enabled: true,
        expanded: None,
        level: None,
    }
}

/// A focusable owner with two items, the first published as focused.
fn mount(world: &mut World) -> (Entity, u64, u64) {
    let (a, b) = (
        allocate_access_overlay_id(world),
        allocate_access_overlay_id(world),
    );
    let mut first = item(a, AccessRole::ListItem, "");
    first.focused = true;
    let owner = world.spawn((
        Layout::column(),
        Focusable,
        AccessOverlayActivate(activate),
        AccessOverlay {
            nodes: vec![first, item(b, AccessRole::ListItem, "")],
        },
    ));
    (owner, a, b)
}

#[test]
fn activatable_nodes_are_links_with_a_target_and_focusable_command_items() {
    let id = 1 << 63 | 1;
    assert!(access_overlay_node_activatable(&item(
        id,
        AccessRole::Link,
        "a.md"
    )));
    assert!(!access_overlay_node_activatable(&item(
        id,
        AccessRole::Link,
        ""
    )));
    for role in [
        AccessRole::Button,
        AccessRole::ListItem,
        AccessRole::TreeItem,
        AccessRole::Option,
    ] {
        assert!(
            access_overlay_node_activatable(&item(id, role, "")),
            "{role:?}"
        );
        let mut off = item(id, role, "");
        off.enabled = false;
        assert!(!access_overlay_node_activatable(&off), "disabled {role:?}");
        let mut passive = item(id, role, "");
        passive.focusable = false;
        assert!(
            !access_overlay_node_activatable(&passive),
            "unfocusable {role:?}"
        );
    }
    for role in [
        AccessRole::Paragraph,
        AccessRole::Heading,
        AccessRole::Image,
    ] {
        assert!(
            !access_overlay_node_activatable(&item(id, role, "")),
            "{role:?}"
        );
    }
}

#[test]
fn a_list_item_overlay_node_activates_through_its_owner() {
    let mut app = App::new();
    let world = app.world_mut();
    let (owner, a, _) = mount(world);
    let command = AccessCommand::ActivateOverlay {
        entity: owner,
        node: a,
    };
    assert_eq!(
        try_apply_access(world, command.clone()),
        AccessCommandResult::Applied
    );
    let Activated(e, id) = world.resource::<Activated>().unwrap();
    assert_eq!((*e, *id), (owner, a));
    world.insert(owner, Hidden);
    assert_eq!(
        try_apply_access(world, command),
        AccessCommandResult::Rejected
    );
}

#[test]
fn a_focused_item_is_the_active_descendant_only_while_its_owner_has_focus() {
    let mut app = App::new();
    let world = app.world_mut();
    let (owner, a, b) = mount(world);
    let focused = |world: &World| -> Vec<u64> {
        access_tree(world)
            .nodes
            .iter()
            .filter(|n| n.focused)
            .map(|n| n.id)
            .collect()
    };
    assert!(
        focused(world).is_empty(),
        "a stale item flag claims nothing"
    );
    world.insert_resource(Focus {
        entity: Some(owner),
    });
    assert_eq!(focused(world), [a], "the item, not the owner");
    for node in &mut world.get_mut::<AccessOverlay>(owner).unwrap().nodes {
        node.focused = node.id == b;
    }
    assert_eq!(focused(world), [b]);
    for node in &mut world.get_mut::<AccessOverlay>(owner).unwrap().nodes {
        node.focused = false;
    }
    assert_eq!(
        focused(world),
        [access_id(owner)],
        "no item: the owner itself"
    );
}
