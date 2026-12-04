//! The force layout: links pull to length, pins hold, it sleeps and wakes.
use rndr_graph::{ForceLayout, LayoutLink, LayoutNode};

fn node(id: &str, radius: f64, mass: f64, at: [f64; 2]) -> LayoutNode {
    LayoutNode {
        id: id.into(),
        radius,
        mass,
        seed: Some(at),
    }
}

fn link(from: &str, to: &str, distance: f64, strength: f64) -> LayoutLink {
    LayoutLink {
        from: from.into(),
        to: to.into(),
        distance,
        strength,
        while_dragging: 1.0,
    }
}

fn gap(layout: &ForceLayout, a: &str, b: &str) -> f64 {
    let (a, b) = (layout.position(a).unwrap(), layout.position(b).unwrap());
    (a[0] - b[0]).hypot(a[1] - b[1])
}

#[test]
fn a_link_pulls_its_ends_toward_its_length() {
    let mut layout = ForceLayout::new();
    layout.set_graph(
        &[
            node("a", 14.0, 2.9, [0.0, 0.0]),
            node("b", 6.0, 1.1, [400.0, 0.0]),
        ],
        &[link("a", "b", 90.0, 0.3)],
        [800.0, 600.0],
    );
    let before = gap(&layout, "a", "b");
    for _ in 0..80 {
        layout.tick();
    }
    assert!(gap(&layout, "a", "b") < before);
}

#[test]
fn a_pinned_node_stays_put_while_its_neighbors_move() {
    let mut layout = ForceLayout::new();
    layout.set_graph(
        &[
            node("a", 14.0, 2.9, [200.0, 200.0]),
            node("b", 6.0, 1.1, [360.0, 200.0]),
            node("c", 6.0, 1.1, [40.0, 200.0]),
        ],
        &[link("a", "b", 90.0, 0.38), link("a", "c", 90.0, 0.38)],
        [800.0, 600.0],
    );
    layout.pin("a", [220.0, 240.0]);
    for _ in 0..40 {
        layout.tick();
    }
    assert_eq!(layout.position("a"), Some([220.0, 240.0]));
    assert_ne!(layout.position("b"), Some([360.0, 200.0]));
    assert!(!layout.sleeping(), "a held node keeps it warm");
    layout.unpin("a");
    let mut steps = 0;
    while layout.tick() {
        steps += 1;
        assert!(steps < 400);
    }
    assert!(layout.sleeping());
}

#[test]
fn it_cools_to_sleep_and_a_restart_wakes_it() {
    let mut layout = ForceLayout::new();
    layout.set_graph(
        &[
            node("a", 12.0, 2.6, [100.0, 100.0]),
            node("b", 12.0, 2.6, [300.0, 120.0]),
        ],
        &[link("a", "b", 256.0, 0.018)],
        [800.0, 600.0],
    );
    let mut steps = 0;
    while layout.tick() {
        steps += 1;
        assert!(steps < 400, "sleeps eventually");
    }
    assert!(steps > 10);
    assert!(layout.sleeping());
    assert!(!layout.tick(), "asleep, a tick does nothing");
    layout.restart(0.5);
    assert!(!layout.sleeping());
    assert!(layout.tick());
}

#[test]
fn loose_links_go_slack_while_a_node_is_held() {
    let run = |while_dragging: f64| {
        let mut layout = ForceLayout::new();
        layout.set_graph(
            &[
                node("a", 10.0, 1.0, [100.0, 300.0]),
                node("b", 10.0, 1.0, [700.0, 300.0]),
            ],
            &[LayoutLink {
                while_dragging,
                ..link("a", "b", 100.0, 0.5)
            }],
            [800.0, 600.0],
        );
        layout.pin("a", [100.0, 300.0]);
        for _ in 0..30 {
            layout.tick();
        }
        layout.position("b").unwrap()[0]
    };
    assert!(run(1.0) < 650.0, "a firm link pulls the other end in");
    assert!(run(0.0) > 690.0, "a slack one leaves it");
}

#[test]
fn positions_carry_over_by_id_and_unknown_links_are_dropped() {
    let mut layout = ForceLayout::new();
    layout.set_graph(&[node("a", 10.0, 1.0, [50.0, 60.0])], &[], [800.0, 600.0]);
    for _ in 0..5 {
        layout.tick();
    }
    let kept = layout.position("a").unwrap();
    layout.set_graph(
        &[
            node("a", 10.0, 1.0, [0.0, 0.0]),
            LayoutNode {
                id: "b".into(),
                radius: 10.0,
                mass: 1.0,
                seed: None,
            },
        ],
        &[link("a", "missing", 50.0, 0.3)],
        [800.0, 600.0],
    );
    assert_eq!(layout.position("a"), Some(kept), "kept, not reseeded");
    let b = layout.position("b").unwrap();
    assert!(b[0].is_finite() && b[1].is_finite(), "placed on the ring");
    let ids: Vec<&str> = layout.positions().map(|(id, _)| id).collect();
    assert_eq!(ids, ["a", "b"]);
    for _ in 0..3 {
        layout.tick();
    }
}
