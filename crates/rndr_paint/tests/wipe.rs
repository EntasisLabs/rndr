//! `Wipe` adds a mask pass to the node's group, after its filters and any
//! dissolve; a finished wipe draws nothing, and glass fades with it.

use rndr_core::filter::{wipe_wire, Dissolve, Wipe, WipePattern};
use rndr_core::{
    set_parent, App, Color, Entity, Filter, Filters, Layout, Material, Radius, Size, Viewport,
};
use rndr_paint::{frame, FilterChain, Op};

const RED: Color = Color::rgb(1.0, 0.0, 0.0);

/// A red 80×60 node with a child, inside a 200×100 root.
fn app() -> (App, Entity) {
    let mut app = App::new();
    app.world_mut().insert_resource(Viewport::new(200.0, 100.0));
    let w = app.world_mut();
    let root = w.spawn((Layout {
        width: Size::Px(200.0),
        height: Size::Px(100.0),
        padding: 10.0,
        ..Layout::row()
    },));
    let node = w.spawn((
        Layout {
            width: Size::Px(80.0),
            height: Size::Px(60.0),
            ..Layout::row()
        },
        RED,
    ));
    set_parent(w, node, root);
    let child = w.spawn((
        Layout {
            width: Size::Px(10.0),
            height: Size::Px(10.0),
            ..Layout::row()
        },
        Color::rgb(0.0, 0.0, 1.0),
    ));
    set_parent(w, child, node);
    (app, node)
}

fn chains(app: &mut App) -> Vec<FilterChain> {
    frame(app)
        .draws
        .into_iter()
        .filter_map(|p| match p.op {
            Op::PushLayer(layer) => layer.filters,
            _ => None,
        })
        .collect()
}

fn reds(app: &mut App) -> usize {
    let painted = frame(app);
    let flat = painted.quads.iter().filter(|q| q.color == RED).count();
    let layered: usize = painted
        .draws
        .iter()
        .map(|p| match &p.op {
            Op::Quads(q) => q.iter().filter(|q| q.color == RED).count(),
            _ => 0,
        })
        .sum();
    flat + layered
}

#[test]
fn a_wipe_adds_its_pass_while_it_cuts_and_removes_it_at_zero() {
    let (mut app, node) = app();
    assert!(chains(&mut app).is_empty(), "no wipe, no pass");
    let wipe = Wipe::new(WipePattern::Iris, 0.0);
    app.world_mut().insert(node, wipe);
    assert!(chains(&mut app).is_empty(), "nothing cut yet, no pass");

    let wipe = Wipe::new(
        WipePattern::Blinds {
            count: 5,
            angle: 0.3,
        },
        0.4,
    );
    app.world_mut().insert(node, wipe);
    let got = chains(&mut app);
    assert_eq!(got.len(), 1);
    let (mode, data) = wipe_wire(&wipe);
    assert_eq!(got[0].steps.len(), 1);
    assert_eq!((got[0].steps[0].mode, got[0].steps[0].data), (mode, data));
    // Anchored at the node's layout rect, in points.
    assert_eq!(got[0].origin, [10.0, 10.0]);
    assert_eq!(got[0].size, [80.0, 60.0]);

    app.world_mut().remove::<Wipe>(node);
    assert!(chains(&mut app).is_empty(), "removed with the wipe");
}

#[test]
fn the_wipe_runs_after_the_filters_and_the_dissolve() {
    let (mut app, node) = app();
    let w = app.world_mut();
    w.insert(node, Filters::new([Filter::grayscale()]));
    w.insert(node, Dissolve(0.3));
    w.insert(node, Wipe::new(WipePattern::Clock, 0.6));
    let got = chains(&mut app);
    let modes: Vec<u32> = got[0].steps.iter().map(|s| s.mode).collect();
    assert_eq!(modes, [6, 8, 9]);
}

#[test]
fn a_finished_wipe_draws_nothing_of_the_node() {
    let (mut app, node) = app();
    assert_eq!(reds(&mut app), 1);
    app.world_mut()
        .insert(node, Wipe::new(WipePattern::Linear { angle: 0.0 }, 0.99));
    assert_eq!(reds(&mut app), 1, "still drawn before the end");
    app.world_mut()
        .insert(node, Wipe::new(WipePattern::Linear { angle: 0.0 }, 1.0));
    assert_eq!(reds(&mut app), 0);
    let painted = frame(&mut app);
    assert!(
        !painted
            .draws
            .iter()
            .any(|p| matches!(p.op, Op::PushLayer(_))),
        "no empty layer either"
    );
}

#[test]
fn glass_on_a_wiped_node_fades_with_the_wipe() {
    let opacity = |wipe: Option<f32>, dissolve: Option<f32>| {
        let (mut app, node) = app();
        let w = app.world_mut();
        w.insert(node, Material::glass());
        w.insert(node, Radius(12.0));
        if let Some(a) = wipe {
            w.insert(node, Wipe::new(WipePattern::Iris, a));
        }
        if let Some(d) = dissolve {
            w.insert(node, Dissolve(d));
        }
        frame(&mut app).draws.into_iter().find_map(|p| match p.op {
            Op::Material(m) => Some(m.opacity),
            _ => None,
        })
    };
    assert_eq!(opacity(None, None), Some(1.0));
    assert_eq!(opacity(Some(0.25), None), Some(0.75));
    // Wipe and dissolve both fade it.
    let both = opacity(Some(0.5), Some(0.5)).unwrap();
    assert!((both - 0.25).abs() < 1e-6, "{both}");
    assert_eq!(opacity(Some(1.0), None), None, "gone with the node");
}
