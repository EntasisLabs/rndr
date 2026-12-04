use rndr_core::{
    apply_scroll, despawn, hit_test, layout_propagate, set_parent, spawn_node, toggle_disclosure,
    App, Axis, Clip, Color, Disclosure, Entity, Focus, Focusable, IgnorePointer, Input, Insets,
    Layout, NodeSpec, OwnsDrag, PointerDragOwner, Rect, Scroll, ScrollDrag, Shell, Size, Viewport,
    World, SCROLL_DRAG_SLOP,
};

fn px(w: f32, h: f32) -> Layout {
    Layout {
        axis: Axis::Column,
        gap: 0.0,
        padding: 0.0,
        width: Size::Px(w),
        height: Size::Px(h),
        min_width: 0.0,
        min_height: 0.0,
    }
}

#[test]
fn column_with_padding_and_nested_row() {
    let mut world = World::new();
    world.insert_resource(Viewport::new(400.0, 300.0));

    let column = world.spawn(Layout {
        axis: Axis::Column,
        gap: 8.0,
        padding: 8.0,
        width: Size::Hug,
        height: Size::Hug,
        min_width: 0.0,
        min_height: 0.0,
    });
    let row = world.spawn(Layout {
        axis: Axis::Row,
        gap: 4.0,
        padding: 0.0,
        width: Size::Hug,
        height: Size::Hug,
        min_width: 0.0,
        min_height: 0.0,
    });
    let a = world.spawn(px(10.0, 10.0));
    let b = world.spawn(px(10.0, 10.0));
    set_parent(&mut world, a, row);
    set_parent(&mut world, b, row);
    set_parent(&mut world, row, column);

    layout_propagate(&mut world);

    let column_rect = *world.get::<Rect>(column).unwrap();
    let row_rect = *world.get::<Rect>(row).unwrap();
    let a_rect = *world.get::<Rect>(a).unwrap();
    let b_rect = *world.get::<Rect>(b).unwrap();

    assert_eq!(
        column_rect,
        Rect {
            x: 0.0,
            y: 0.0,
            w: 40.0,
            h: 26.0,
        }
    );
    assert_eq!(
        row_rect,
        Rect {
            x: 8.0,
            y: 8.0,
            w: 24.0,
            h: 10.0,
        }
    );
    assert_eq!(
        a_rect,
        Rect {
            x: 8.0,
            y: 8.0,
            w: 10.0,
            h: 10.0,
        }
    );
    assert_eq!(
        b_rect,
        Rect {
            x: 22.0,
            y: 8.0,
            w: 10.0,
            h: 10.0,
        }
    );
}

#[test]
fn cascade_despawn_closes_the_gap() {
    let mut world = World::new();
    world.insert_resource(Viewport::default());

    let column = world.spawn(Layout {
        axis: Axis::Column,
        gap: 4.0,
        padding: 0.0,
        width: Size::Hug,
        height: Size::Hug,
        min_width: 0.0,
        min_height: 0.0,
    });
    let first = world.spawn(px(20.0, 20.0));
    let middle = world.spawn(px(20.0, 20.0));
    let last = world.spawn(px(20.0, 20.0));
    set_parent(&mut world, first, column);
    set_parent(&mut world, middle, column);
    set_parent(&mut world, last, column);

    let grandchild = world.spawn(px(8.0, 8.0));
    set_parent(&mut world, grandchild, middle);

    layout_propagate(&mut world);
    assert_eq!(world.get::<Rect>(column).unwrap().h, 68.0);

    despawn(&mut world, middle);
    assert!(!world.is_alive(middle));
    assert!(!world.is_alive(grandchild));
    assert!(world.is_alive(first));
    assert!(world.is_alive(last));

    layout_propagate(&mut world);
    assert_eq!(world.get::<Rect>(column).unwrap().h, 44.0);
    assert_eq!(world.get::<Rect>(last).unwrap().y, 24.0);
}

#[test]
fn hit_test_prefers_the_deepest_rect() {
    let mut world = World::new();
    world.insert_resource(Viewport::default());

    let parent = world.spawn(Layout {
        axis: Axis::Column,
        gap: 0.0,
        padding: 0.0,
        width: Size::Px(100.0),
        height: Size::Px(100.0),
        min_width: 0.0,
        min_height: 0.0,
    });
    let child = world.spawn(px(40.0, 40.0));
    set_parent(&mut world, child, parent);
    layout_propagate(&mut world);

    assert_eq!(hit_test(&world, 10.0, 10.0), Some(child));
    assert_eq!(hit_test(&world, 80.0, 80.0), Some(parent));
    assert_eq!(hit_test(&world, 200.0, 200.0), None);
}

#[test]
fn later_sibling_wins_hit_test() {
    let mut world = World::new();
    world.insert_resource(Viewport::default());
    let row = world.spawn(Layout {
        axis: Axis::Row,
        gap: -10.0,
        padding: 0.0,
        width: Size::Hug,
        height: Size::Hug,
        min_width: 0.0,
        min_height: 0.0,
    });
    let first = world.spawn(px(20.0, 20.0));
    let second = world.spawn(px(20.0, 20.0));
    set_parent(&mut world, first, row);
    set_parent(&mut world, second, row);
    layout_propagate(&mut world);

    // Overlap at x=15 because of negative gap.
    assert_eq!(hit_test(&world, 15.0, 5.0), Some(second));
}

#[test]
fn expand_then_collapse_rewrites_layout() {
    let mut world = World::new();
    world.insert_resource(Viewport::new(400.0, 400.0));

    let spec = NodeSpec::branch(
        "Root",
        Color::rgb(0.2, 0.3, 0.4),
        vec![
            NodeSpec::leaf("A", Color::rgb(0.3, 0.4, 0.3)),
            NodeSpec::leaf("B", Color::rgb(0.3, 0.4, 0.3)),
        ],
    );
    let root = spawn_node(&mut world, spec);
    layout_propagate(&mut world);
    let closed = world.get::<Rect>(root).unwrap().h;
    assert_eq!(closed, 36.0);

    toggle_disclosure(&mut world, root);
    assert!(world.get::<Disclosure>(root).unwrap().open);
    layout_propagate(&mut world);
    let open = world.get::<Rect>(root).unwrap().h;
    assert!(open > closed);
    assert_eq!(world.get::<Disclosure>(root).unwrap().spawned.len(), 2);

    toggle_disclosure(&mut world, root);
    assert!(!world.get::<Disclosure>(root).unwrap().open);
    layout_propagate(&mut world);
    assert_eq!(world.get::<Rect>(root).unwrap().h, closed);
}

fn fill_column() -> Layout {
    Layout {
        axis: Axis::Column,
        gap: 0.0,
        padding: 0.0,
        width: Size::Fill,
        height: Size::Fill,
        min_width: 0.0,
        min_height: 0.0,
    }
}

#[test]
fn scrollport_offsets_hug_children_and_records_content() {
    let mut world = World::new();
    world.insert_resource(Viewport::new(100.0, 50.0));

    let port = world.spawn((fill_column(), Scroll::default()));
    let first = world.spawn(px(100.0, 40.0));
    let second = world.spawn(px(100.0, 40.0));
    set_parent(&mut world, first, port);
    set_parent(&mut world, second, port);

    world.get_mut::<Scroll>(port).unwrap().offset = [0.0, -20.0];
    layout_propagate(&mut world);

    let scroll = *world.get::<Scroll>(port).unwrap();
    assert_eq!(scroll.content, [100.0, 80.0]);
    assert_eq!(scroll.offset, [0.0, -20.0]);
    assert_eq!(world.get::<Rect>(port).unwrap().h, 50.0);
    assert_eq!(world.get::<Rect>(first).unwrap().y, -20.0);
    assert_eq!(world.get::<Rect>(second).unwrap().y, 20.0);
}

#[test]
fn overflowed_child_clip_is_intersection_with_port() {
    let mut world = World::new();
    world.insert_resource(Viewport::new(80.0, 50.0));

    let port = world.spawn((fill_column(), Scroll::default()));
    let child = world.spawn(px(80.0, 80.0));
    set_parent(&mut world, child, port);
    layout_propagate(&mut world);

    let port_rect = *world.get::<Rect>(port).unwrap();
    let child_rect = *world.get::<Rect>(child).unwrap();
    let expected = Clip::from_rect(port_rect).intersect(Clip::from_rect(child_rect));
    assert_eq!(*world.get::<Clip>(child).unwrap(), expected);
    assert_eq!(expected.h, 50.0);
}

#[test]
fn hit_test_ignores_rect_outside_clip() {
    let mut world = World::new();
    world.insert_resource(Viewport::new(80.0, 40.0));

    let port = world.spawn((fill_column(), Scroll::default()));
    let child = world.spawn(px(80.0, 80.0));
    set_parent(&mut world, child, port);
    world.get_mut::<Scroll>(port).unwrap().offset = [0.0, -50.0];
    layout_propagate(&mut world);

    let child_rect = *world.get::<Rect>(child).unwrap();
    assert!(child_rect.contains(10.0, -10.0));
    assert_eq!(hit_test(&world, 10.0, -10.0), None);
    assert_eq!(hit_test(&world, 10.0, 10.0), Some(child));
}

#[test]
fn horizontal_wheel_passes_unused_vertical_travel_to_parent() {
    let mut world = World::new();
    world.insert_resource(Viewport::new(100.0, 100.0));
    let outer = world.spawn((fill_column(), Scroll::default()));
    let strip = world.spawn((
        px(100.0, 30.0),
        Scroll::default(),
        rndr_core::HorizontalWheel,
    ));
    let tabs = world.spawn(px(140.0, 30.0));
    let body = world.spawn(px(100.0, 200.0));
    set_parent(&mut world, tabs, strip);
    set_parent(&mut world, strip, outer);
    set_parent(&mut world, body, outer);
    layout_propagate(&mut world);

    let mut input = Input::default();
    input.pointer.position = [10.0, 10.0];
    input.scroll = [0.0, -50.0];
    world.insert_resource(input);
    apply_scroll(&mut world);
    assert_eq!(world.get::<Scroll>(strip).unwrap().offset, [-40.0, 0.0]);
    assert_eq!(world.get::<Scroll>(outer).unwrap().offset, [0.0, -10.0]);
}

#[test]
fn wheel_clamps_and_collapse_resets_offset() {
    let mut world = World::new();
    world.insert_resource(Viewport::new(200.0, 50.0));
    world.insert_resource(Input::default());

    let port = world.spawn((fill_column(), Scroll::default()));
    let spec = NodeSpec::branch(
        "Root",
        Color::rgb(0.2, 0.3, 0.4),
        vec![
            NodeSpec::leaf("A", Color::rgb(0.3, 0.4, 0.3)),
            NodeSpec::leaf("B", Color::rgb(0.3, 0.4, 0.3)),
            NodeSpec::leaf("C", Color::rgb(0.3, 0.4, 0.3)),
        ],
    );
    let node = spawn_node(&mut world, spec);
    set_parent(&mut world, node, port);
    layout_propagate(&mut world);
    assert_eq!(world.get::<Scroll>(port).unwrap().offset[1], 0.0);

    toggle_disclosure(&mut world, node);
    layout_propagate(&mut world);
    let content = world.get::<Scroll>(port).unwrap().content[1];
    assert!(content > 50.0);

    world.resource_mut::<Input>().unwrap().scroll = [0.0, -400.0];
    world.resource_mut::<Input>().unwrap().pointer.position = [20.0, 20.0];
    apply_scroll(&mut world);
    layout_propagate(&mut world);
    let scrolled = world.get::<Scroll>(port).unwrap().offset[1];
    assert_eq!(scrolled, 50.0 - content);

    toggle_disclosure(&mut world, node);
    layout_propagate(&mut world);
    assert_eq!(world.get::<Scroll>(port).unwrap().offset[1], 0.0);
}

#[test]
fn insets_place_the_root_inside_the_safe_rect() {
    let mut world = World::new();
    let mut viewport = Viewport::new(200.0, 100.0);
    viewport.insets = Insets {
        top: 10.0,
        right: 4.0,
        bottom: 6.0,
        left: 8.0,
    };
    world.insert_resource(viewport);

    let root = world.spawn(fill_column());
    layout_propagate(&mut world);

    assert_eq!(
        *world.get::<Rect>(root).unwrap(),
        Rect {
            x: 8.0,
            y: 10.0,
            w: 188.0,
            h: 84.0,
        }
    );
    assert_eq!(hit_test(&world, 4.0, 4.0), None);
    assert_eq!(hit_test(&world, 8.0, 10.0), Some(root));
}

#[test]
fn fill_respects_min_height() {
    let mut world = World::new();
    world.insert_resource(Viewport::new(100.0, 20.0));
    let parent = world.spawn(fill_column());
    let mut child = fill_column();
    child.min_height = 30.0;
    let child = world.spawn(child);
    set_parent(&mut world, child, parent);
    layout_propagate(&mut world);
    assert_eq!(world.get::<Rect>(child).unwrap().h, 30.0);
}

#[test]
fn scale_snaps_edges_to_physical_pixels() {
    let mut world = World::new();
    let mut viewport = Viewport::new(100.0, 50.0);
    viewport.scale = 2.0;
    world.insert_resource(viewport);
    let node = world.spawn(px(10.25, 8.2));
    layout_propagate(&mut world);
    let rect = *world.get::<Rect>(node).unwrap();
    assert_eq!(rect.w, 10.5);
    assert_eq!(rect.h, 8.0);
}

#[test]
fn hug_label_uses_the_face_line_height() {
    let mut world = World::new();
    world.insert_resource(Viewport::new(200.0, 200.0));
    let mut layout = Layout::column();
    layout.height = Size::Hug;
    layout.width = Size::Px(200.0);
    let node = world.spawn((layout, rndr_core::Label::new("hello")));
    layout_propagate(&mut world);
    let rect = *world.get::<Rect>(node).unwrap();
    assert_eq!(rect.h, 36.0);
    assert_eq!(rect.w, 200.0);
}

#[test]
fn scale_does_not_change_point_layout() {
    let mut world = World::new();
    let mut viewport = Viewport::new(100.0, 50.0);
    viewport.scale = 2.0;
    world.insert_resource(viewport);

    let root = world.spawn(fill_column());
    layout_propagate(&mut world);

    let rect = *world.get::<Rect>(root).unwrap();
    assert_eq!(rect.x, 0.0);
    assert_eq!(rect.y, 0.0);
    assert_eq!(rect.w, 100.0);
    assert_eq!(rect.h, 50.0);
    assert_eq!(viewport.to_physical(16.0), 32.0);
    assert_eq!(viewport.to_points(32.0), 16.0);

    viewport.scale = 0.0;
    assert_eq!(viewport.pixels_per_point(), 1.0);
    assert_eq!(viewport.to_points(16.0), 16.0);
}

fn press_drag(world: &mut World, x: f32, y: f32, pressed: bool, down: bool) {
    let input = world.resource_mut::<Input>().unwrap();
    input.pointer.position = [x, y];
    input.pointer.pressed = pressed;
    input.pointer.down = down;
    apply_scroll(world);
    layout_propagate(world);
}

#[test]
fn pointer_drag_scrolls_after_slop_and_stops_on_release() {
    let mut world = World::new();
    world.insert_resource(Viewport::new(100.0, 50.0));
    world.insert_resource(Input::default());

    let port = world.spawn((fill_column(), Scroll::default()));
    let first = world.spawn(px(100.0, 40.0));
    let second = world.spawn(px(100.0, 40.0));
    set_parent(&mut world, first, port);
    set_parent(&mut world, second, port);
    layout_propagate(&mut world);

    press_drag(&mut world, 10.0, 10.0, true, true);
    assert_eq!(world.get::<Scroll>(port).unwrap().offset[1], 0.0);
    assert_eq!(world.resource::<ScrollDrag>().unwrap().entity, Some(port));

    press_drag(&mut world, 10.0, 10.0 + SCROLL_DRAG_SLOP - 1.0, false, true);
    assert_eq!(world.get::<Scroll>(port).unwrap().offset[1], 0.0);
    assert!(!world.resource::<ScrollDrag>().unwrap().active);

    // Last sample sat 3 points below the press. This sample is 4 points above it,
    // so the first scrolling frame moves by 7.
    press_drag(&mut world, 10.0, 10.0 - SCROLL_DRAG_SLOP, false, true);
    assert_eq!(world.get::<Scroll>(port).unwrap().offset[1], -7.0);

    let held = world.get::<Scroll>(port).unwrap().offset[1];
    press_drag(&mut world, 10.0, 0.0, false, false);
    assert_eq!(world.get::<Scroll>(port).unwrap().offset[1], held);
    assert!(world.resource::<ScrollDrag>().unwrap().entity.is_none());
    press_drag(&mut world, 10.0, 40.0, false, false);
    assert_eq!(world.get::<Scroll>(port).unwrap().offset[1], held);
}

#[test]
fn pointer_drag_selects_the_pressed_row() {
    let mut app = App::new();
    app.add_plugin(Shell);
    app.world_mut().insert_resource(Viewport::new(100.0, 50.0));
    let (port, row) = {
        let world = app.world_mut();
        let port = world.spawn((fill_column(), Scroll::default()));
        let row = world.spawn((px(100.0, 40.0), Focusable));
        let rest = world.spawn(px(100.0, 40.0));
        set_parent(world, row, port);
        set_parent(world, rest, port);
        (port, row)
    };
    app.update();

    {
        let input = app.world_mut().resource_mut::<Input>().unwrap();
        input.pointer.position = [10.0, 10.0];
        input.pointer.pressed = true;
        input.pointer.down = true;
    }
    app.update();
    assert_eq!(app.world().resource::<Focus>().unwrap().entity, Some(row));
    assert_eq!(app.world().get::<Scroll>(port).unwrap().offset[1], 0.0);

    {
        let input = app.world_mut().resource_mut::<Input>().unwrap();
        input.pointer.position = [10.0, 10.0 - SCROLL_DRAG_SLOP - 6.0];
        input.pointer.pressed = false;
        input.pointer.down = true;
    }
    app.update();
    assert_eq!(app.world().resource::<Focus>().unwrap().entity, Some(row));
    assert_eq!(
        app.world().get::<Scroll>(port).unwrap().offset[1],
        -(SCROLL_DRAG_SLOP + 6.0)
    );
}

#[test]
fn ignore_pointer_lets_the_hit_fall_through() {
    let mut world = World::new();
    world.insert_resource(Viewport::new(100.0, 80.0));
    let parent = world.spawn(px(100.0, 80.0));
    let back = world.spawn(px(100.0, 80.0));
    let front = world.spawn((px(100.0, 80.0), IgnorePointer));
    set_parent(&mut world, back, parent);
    set_parent(&mut world, front, parent);
    layout_propagate(&mut world);
    assert_eq!(hit_test(&world, 10.0, 10.0), Some(back));
}

fn claim_press(_: &World, _: Entity) -> bool {
    true
}

#[test]
fn pointer_drag_owner_does_not_capture_the_scrollport() {
    let mut world = World::new();
    world.insert_resource(Viewport::new(100.0, 50.0));
    world.insert_resource(Input::default());
    world.insert_resource(PointerDragOwner(claim_press));
    let port = world.spawn((fill_column(), Scroll::default()));
    let row = world.spawn(px(100.0, 40.0));
    let rest = world.spawn(px(100.0, 40.0));
    set_parent(&mut world, row, port);
    set_parent(&mut world, rest, port);
    layout_propagate(&mut world);
    press_drag(&mut world, 10.0, 10.0, true, true);
    press_drag(&mut world, 10.0, 10.0 - 30.0, false, true);
    assert_eq!(world.get::<Scroll>(port).unwrap().offset[1], 0.0);
    assert!(world.resource::<ScrollDrag>().unwrap().entity.is_none());
}

#[test]
fn a_press_inside_an_owns_drag_entity_does_not_scroll_its_port() {
    let mut world = World::new();
    world.insert_resource(Viewport::new(100.0, 50.0));
    world.insert_resource(Input::default());
    let port = world.spawn((fill_column(), Scroll::default()));
    let framer = world.spawn((px(100.0, 40.0), OwnsDrag));
    let inner = world.spawn(px(100.0, 40.0));
    let rest = world.spawn(px(100.0, 40.0));
    set_parent(&mut world, framer, port);
    set_parent(&mut world, inner, framer);
    set_parent(&mut world, rest, port);
    layout_propagate(&mut world);
    // A child of the owner counts as the owner.
    press_drag(&mut world, 10.0, 10.0, true, true);
    press_drag(&mut world, 10.0, 10.0 - 30.0, false, true);
    assert_eq!(world.get::<Scroll>(port).unwrap().offset[1], 0.0);
    assert!(world.resource::<ScrollDrag>().unwrap().entity.is_none());
    press_drag(&mut world, 10.0, 10.0 - 30.0, false, false);
    // Outside it, the same drag scrolls.
    press_drag(&mut world, 10.0, 45.0, true, true);
    press_drag(&mut world, 10.0, 15.0, false, true);
    assert!(world.get::<Scroll>(port).unwrap().offset[1] < 0.0);
}
