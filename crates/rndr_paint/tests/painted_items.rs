//! Painted items published for assistive technology: where they are on
//! screen, which is focused, and what a Click on one means once the list
//! has changed.

use rndr_core::{AccessOverlay, AccessRole, Rect, SurfaceSlot, World};
use rndr_paint::items::{self, Item, Shape};

#[test]
fn named_items_are_published_where_they_show_and_keep_their_ids_while_listed() {
    let mut world = World::new();
    let slot = world.spawn((
        SurfaceSlot { id: 9 },
        Rect {
            x: 200.0,
            y: 100.0,
            w: 400.0,
            h: 300.0,
        },
    ));
    let list = vec![
        Item::new(1_u32, Shape::circle([50.0, 40.0], 10.0)).named("Sam"),
        Item::new(2, Shape::circle([150.0, 40.0], 10.0)).named("Projects"),
        // Under the pointer only.
        Item::new(3, Shape::circle([0.0, 0.0], 300.0)),
    ];
    items::publish(&mut world, 9, &list, Some(&2));
    let nodes = world.get::<AccessOverlay>(slot).unwrap().nodes.clone();
    assert_eq!(nodes.len(), 2);
    assert_eq!(nodes[0].name, "Sam");
    assert_eq!(nodes[0].role, AccessRole::ListItem);
    assert_eq!(
        nodes[0].bounds,
        Rect {
            x: 240.0,
            y: 130.0,
            w: 20.0,
            h: 20.0
        }
    );
    assert!(!nodes[0].focused && nodes[1].focused && nodes[1].selected);
    let (sam, projects) = (nodes[0].id, nodes[1].id);
    assert_ne!(sam, projects);
    assert_eq!(items::key_of::<u32>(&world, slot, projects), Some(2));

    // Sam leaves and comes back: Projects keeps its id, Sam gets a new one,
    // and a Click meant for the old Sam is refused.
    items::publish(&mut world, 9, &list[1..], None);
    assert_eq!(items::key_of::<u32>(&world, slot, sam), None);
    items::publish(&mut world, 9, &list, None);
    let again = world.get::<AccessOverlay>(slot).unwrap().nodes.clone();
    assert_eq!(again[1].id, projects);
    assert_ne!(again[0].id, sam);
    assert_eq!(items::key_of::<u32>(&world, slot, again[0].id), Some(1));
    assert!(again.iter().all(|n| !n.focused));
}
