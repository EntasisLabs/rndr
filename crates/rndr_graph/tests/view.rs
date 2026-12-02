//! The graph view on a surface: dragging a node pins it, dragging space
//! pans, a double press activates, it fits once settled, and the focus
//! fades the rest back.
use rndr_core::{Color, Input, Layout, Pointer, Rect, SurfaceSlot, Time, World};
use rndr_graph::{view, Bend, Edge, EdgeStyle, Graph, GraphView, Node, NodeStyle, Shape};
use rndr_paint::{Canvas, CanvasRegistry};
use std::time::Duration;

const SLOT: u64 = 9;

fn node(id: &str, at: [f64; 2]) -> Node {
    Node {
        id: id.into(),
        label: id.into(),
        shape: Shape::Circle,
        radius: 12.0,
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
        distance: 120.0,
        strength: 0.3,
        while_dragging: 1.0,
        style: EdgeStyle {
            color: Color::WHITE,
            width: 1.0,
            dash: vec![3.0, 5.0],
            bend: Bend::Fixed(8.0),
        },
    }
}

fn graph() -> Graph {
    Graph {
        nodes: vec![
            node("a", [200.0, 200.0]),
            node("b", [320.0, 200.0]),
            node("c", [500.0, 300.0]),
        ],
        edges: vec![edge("a", "b")],
    }
}

/// A 600×400 slot at (100, 50) with the view installed.
fn world() -> World {
    let mut world = World::new();
    let slot = world.spawn((Layout::column(), SurfaceSlot { id: SLOT }));
    world.insert(
        slot,
        Rect {
            x: 100.0,
            y: 50.0,
            w: 600.0,
            h: 400.0,
        },
    );
    view::install(&mut world, GraphView::new(graph(), SLOT));
    world
}

struct Clock(f64);

impl Clock {
    /// One frame a sixtieth of a second on, with the pointer at `at` (slot
    /// points).
    fn frame(&mut self, world: &mut World, at: [f32; 2], pressed: bool, down: bool) {
        self.0 += 1.0 / 60.0;
        world.insert_resource(Time {
            now: Duration::from_secs_f64(self.0),
            delta: Duration::from_secs_f64(1.0 / 60.0),
            frame: 0,
        });
        world.insert_resource(Input {
            pointer: Pointer {
                position: [at[0] + 100.0, at[1] + 50.0],
                pressed,
                down,
                released: !down && !pressed,
                ..Pointer::default()
            },
            ..Input::default()
        });
        view::update(world);
    }
}

fn view_of(world: &World) -> &GraphView {
    world.resource::<GraphView>().unwrap()
}

/// Where node `id` shows, in slot points.
fn shown(world: &World, id: &str) -> [f32; 2] {
    let v = view_of(world);
    let p = v.camera.content_to_view(v.layout().position(id).unwrap());
    [p[0] as f32, p[1] as f32]
}

fn settle(world: &mut World, clock: &mut Clock) {
    for _ in 0..600 {
        clock.frame(world, [590.0, 390.0], false, false);
        let v = view_of(world);
        if v.layout().sleeping() && v.layout().alpha() == 0.0 {
            break;
        }
    }
}

#[test]
fn dragging_a_node_pins_it_under_the_pointer_and_selects_it() {
    let mut world = world();
    let mut clock = Clock(0.0);
    clock.frame(&mut world, [590.0, 390.0], false, false);
    let at = shown(&world, "a");
    clock.frame(&mut world, at, true, true);
    assert_eq!(view_of(&world).selected.as_deref(), Some("a"));
    let to = [at[0] + 40.0, at[1] + 30.0];
    for _ in 0..10 {
        clock.frame(&mut world, to, false, true);
    }
    let held = shown(&world, "a");
    assert!(
        (held[0] - to[0]).abs() < 0.5 && (held[1] - to[1]).abs() < 0.5,
        "{held:?}"
    );
    assert_eq!(
        view_of(&world).hovered(),
        Some("a"),
        "the held node stays hovered"
    );
    clock.frame(&mut world, to, false, false);
    clock.frame(&mut world, to, false, false);
    assert_ne!(
        shown(&world, "a"),
        held,
        "let go, it moves with the layout again"
    );
}

#[test]
fn dragging_empty_space_pans_and_clears_the_selection() {
    let mut world = world();
    let mut clock = Clock(0.0);
    clock.frame(&mut world, [590.0, 390.0], false, false);
    world.resource_mut::<GraphView>().unwrap().selected = Some("a".into());
    let before = view_of(&world).camera;
    clock.frame(&mut world, [20.0, 380.0], true, true);
    clock.frame(&mut world, [60.0, 360.0], false, true);
    let after = view_of(&world).camera;
    assert_eq!(view_of(&world).selected, None);
    assert!((after.pan_x - before.pan_x - 40.0).abs() < 1e-6);
    assert!((after.pan_y - before.pan_y + 20.0).abs() < 1e-6);
}

#[test]
fn a_double_press_on_a_node_activates_it() {
    let mut world = world();
    let mut clock = Clock(0.0);
    clock.frame(&mut world, [590.0, 390.0], false, false);
    let at = shown(&world, "c");
    clock.frame(&mut world, at, true, true);
    clock.frame(&mut world, at, false, false);
    assert!(world
        .resource_mut::<GraphView>()
        .unwrap()
        .take_activated()
        .is_empty());
    let at = shown(&world, "c");
    clock.frame(&mut world, at, true, true);
    clock.frame(&mut world, at, false, false);
    let activated = world.resource_mut::<GraphView>().unwrap().take_activated();
    assert_eq!(activated, ["c"]);
    assert!(world
        .resource_mut::<GraphView>()
        .unwrap()
        .take_activated()
        .is_empty());
}

#[test]
fn once_settled_it_fits_the_whole_graph_in_the_slot() {
    let mut world = world();
    let mut clock = Clock(0.0);
    settle(&mut world, &mut clock);
    for _ in 0..30 {
        clock.frame(&mut world, [590.0, 390.0], false, false);
    }
    for id in ["a", "b", "c"] {
        let [x, y] = shown(&world, id);
        assert!(
            (0.0..=600.0).contains(&x) && (0.0..=400.0).contains(&y),
            "{id} at {x},{y}"
        );
    }
    assert!(view_of(&world).camera.zoom <= 1.6);
}

#[test]
fn hovering_fades_in_its_neighborhood_and_out_again() {
    let mut world = world();
    let mut clock = Clock(0.0);
    settle(&mut world, &mut clock);
    let at = shown(&world, "a");
    clock.frame(&mut world, at, false, false);
    assert_eq!(view_of(&world).hovered(), Some("a"));
    let paint = |world: &World| {
        let painter = world
            .resource::<CanvasRegistry>()
            .unwrap()
            .get(SLOT)
            .unwrap();
        let mut canvas = Canvas::new();
        painter.paint(world, &mut canvas);
        canvas.into_scene().commands.len()
    };
    assert!(paint(&world) > 0);
    for _ in 0..20 {
        let at = shown(&world, "a");
        clock.frame(&mut world, at, false, false);
    }
    clock.frame(&mut world, [590.0, 5.0], false, false);
    assert_eq!(view_of(&world).hovered(), None);
    for _ in 0..20 {
        clock.frame(&mut world, [590.0, 5.0], false, false);
    }
    assert!(paint(&world) > 0);
}

#[test]
fn a_new_graph_keeps_positions_and_drops_a_vanished_selection() {
    let mut world = world();
    let mut clock = Clock(0.0);
    clock.frame(&mut world, [590.0, 390.0], false, false);
    let a = view_of(&world).layout().position("a");
    {
        let v = world.resource_mut::<GraphView>().unwrap();
        v.selected = Some("c".into());
        let mut g = graph();
        g.nodes.retain(|n| n.id != "c");
        v.set_graph(g);
        assert_eq!(v.selected, None);
    }
    clock.frame(&mut world, [590.0, 390.0], false, false);
    let v = view_of(&world);
    assert!(v.layout().position("c").is_none());
    let now = v.layout().position("a").unwrap();
    let was = a.unwrap();
    assert!(
        (now[0] - was[0]).hypot(now[1] - was[1]) < 20.0,
        "carried over, not reseeded"
    );
}

#[test]
fn the_layout_steps_at_the_same_pace_at_60_and_120_hz() {
    let alpha_after = |hz: f64, frames: usize| {
        let mut world = world();
        for i in 1..=frames {
            world.insert_resource(Time {
                now: Duration::from_secs_f64(i as f64 / hz),
                delta: Duration::from_secs_f64(1.0 / hz),
                frame: i as u64,
            });
            world.insert_resource(Input::default());
            view::update(&mut world);
        }
        view_of(&world).layout().alpha()
    };
    let sixty = alpha_after(60.0, 30);
    let one_twenty = alpha_after(120.0, 60);
    assert!(sixty > 0.0);
    assert!((sixty - one_twenty).abs() < 1e-9, "{sixty} vs {one_twenty}");
}
