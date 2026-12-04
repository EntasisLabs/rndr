//! Paint decorations become typed quads in paint order.

use rndr_core::{
    set_parent, App, Border, BorderSides, ClipRounded, Color, Corners, Entity, Gradient, Layout,
    Shadow, Shadows, Size, Viewport,
};
use rndr_paint::{frame, Band, BandAxis, QuadKind, QuadShape};

fn boxed(app: &mut App, w: f32, h: f32, color: Color) -> Entity {
    app.world_mut().spawn((
        Layout {
            width: Size::Px(w),
            height: Size::Px(h),
            ..Layout::row()
        },
        color,
    ))
}

fn scene() -> (App, Entity) {
    let mut app = App::new();
    app.world_mut().insert_resource(Viewport::new(200.0, 100.0));
    let root = boxed(&mut app, 200.0, 100.0, Color::rgb(1.0, 1.0, 1.0));
    let tile = boxed(&mut app, 40.0, 40.0, Color::rgb(0.5, 0.5, 0.5));
    set_parent(app.world_mut(), tile, root);
    (app, tile)
}

#[test]
fn undecorated_quads_keep_the_plain_shape() {
    let (mut app, tile) = scene();
    app.world_mut().insert(
        tile,
        Border {
            color: Color::rgb(0.0, 0.0, 0.0),
            width: 1.0,
        },
    );
    let plain = frame(&mut app);
    assert_eq!(plain.quads.len(), 3);
    assert!(plain.quads[..2]
        .iter()
        .all(|q| q.shape == QuadShape::default()));
    // The border is a ring, antialiased as the fill is.
    let widths = [1.0; 4];
    let dash = [0.0; 2];
    assert_eq!(plain.quads[2].shape.kind, QuadKind::Ring { widths, dash });
    assert!(plain.draws.is_empty());
}

#[test]
fn an_opaque_border_hides_the_edge_of_a_rounded_fill() {
    let (mut app, tile) = scene();
    let border = |a: f32| Border {
        color: Color::rgba(0.0, 0.0, 0.0, a),
        width: 2.0,
    };
    app.world_mut().insert(tile, border(1.0));
    let fill = |app: &mut App| {
        let q = frame(app).quads[1].clone();
        (q.rect.x, q.rect.w, q.radius)
    };
    // Square corners need nothing.
    assert_eq!(fill(&mut app), (0.0, 40.0, 0.0));
    app.world_mut().insert(tile, rndr_core::Radius(99.0));
    assert_eq!(fill(&mut app), (1.0, 38.0, 19.0));
    // A translucent border still shows the fill under all of it.
    app.world_mut().insert(tile, border(0.5));
    assert_eq!(fill(&mut app), (0.0, 40.0, 99.0));
}

#[test]
fn decorations_paint_shadow_fill_gradient_inset_then_ring() {
    let (mut app, tile) = scene();
    let world = app.world_mut();
    world.insert(tile, Corners([8.0, 0.0, 8.0, 0.0]));
    world.insert(
        tile,
        Gradient::vertical(Color::rgb(1.0, 0.0, 0.0), Color::rgb(0.0, 0.0, 1.0)),
    );
    let mut inset = Shadow::drop(2.0, 4.0, Color::rgba(0.0, 0.0, 0.0, 0.5));
    inset.inset = true;
    world.insert(
        tile,
        Shadows(vec![
            Shadow::drop(4.0, 8.0, Color::rgba(0.0, 0.0, 0.0, 0.5)),
            inset,
        ]),
    );
    world.insert(
        tile,
        Border {
            color: Color::rgb(0.0, 0.0, 0.0),
            width: 1.0,
        },
    );
    world.insert(
        tile,
        BorderSides::uniform(Color::rgb(0.0, 0.0, 1.0), 2.0).dashed(4.0, 2.0),
    );
    let painted = frame(&mut app);
    assert!(
        painted.draws.is_empty(),
        "BorderSides replaces the Border path"
    );
    let quads = &painted.quads[1..];
    assert_eq!(quads.len(), 5, "{quads:#?}");
    let corners = Some([8.0, 0.0, 8.0, 0.0]);
    match quads[0].shape.kind {
        QuadKind::Shadow {
            shape,
            element,
            sigma,
            inset: false,
            ..
        } => {
            assert_eq!(sigma, 4.0, "blur is 2 sigma");
            assert_eq!((shape.y, element.y), (4.0, 0.0));
            assert!(quads[0].rect.x < 0.0 && quads[0].rect.h > 40.0);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(quads[1].shape.kind, QuadKind::Fill);
    assert_eq!(quads[1].shape.corners, corners);
    match quads[2].shape.kind {
        QuadKind::Linear {
            start,
            end,
            range,
            extend,
            ..
        } => {
            assert_eq!((start, end), ([20.0, 0.0], [20.0, 40.0]));
            assert_eq!((range, extend), ([0.0, 1.0], [true, true]));
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        quads[3].shape.kind,
        QuadKind::Shadow { inset: true, .. }
    ));
    assert_eq!(
        quads[4].shape.kind,
        QuadKind::Ring {
            widths: [2.0; 4],
            dash: [4.0, 2.0],
        }
    );
    assert!(quads.iter().all(|q| q.shape.corners == corners));
}

#[test]
fn clip_rounded_masks_the_subtree_and_inner_masks_win() {
    let (mut app, tile) = scene();
    let child = boxed(&mut app, 20.0, 20.0, Color::rgb(1.0, 0.0, 0.0));
    let inner = boxed(&mut app, 10.0, 10.0, Color::rgb(0.0, 0.0, 1.0));
    let world = app.world_mut();
    set_parent(world, child, tile);
    set_parent(world, inner, child);
    world.insert(tile, ClipRounded::radius(10.0).feathered(4.0));
    world.insert(inner, ClipRounded::radius(2.0));
    let painted = frame(&mut app);
    let quads = &painted.quads;
    assert_eq!(quads.len(), 4, "{quads:#?}");
    assert_eq!(
        quads[0].shape.round_clip, None,
        "the root is outside the mask"
    );
    let outer = quads[1].shape.round_clip.expect("the tile masks itself");
    assert_eq!(outer.rect, quads[1].rect);
    assert_eq!(outer.corners, [10.0; 4]);
    assert_eq!(outer.feather, 4.0);
    assert_eq!(quads[2].shape.round_clip, Some(outer));
    let nested = quads[3].shape.round_clip.expect("inner mask");
    assert_eq!(nested.corners, [2.0; 4]);
    assert_eq!(nested.rect, quads[3].rect);
}

#[test]
fn a_rounded_clip_masks_content_but_not_the_shadow_its_own_node_casts() {
    let (mut app, tile) = scene();
    let child = boxed(&mut app, 20.0, 20.0, Color::rgb(1.0, 0.0, 0.0));
    let world = app.world_mut();
    set_parent(world, child, tile);
    world.insert(tile, ClipRounded::radius(10.0));
    world.insert(
        child,
        Shadows(vec![Shadow::drop(
            4.0,
            8.0,
            Color::rgba(0.0, 0.0, 0.0, 0.3),
        )]),
    );
    world.insert(
        tile,
        Shadows(vec![
            Shadow::drop(4.0, 8.0, Color::rgba(0.0, 0.0, 0.0, 0.3)),
            Shadow::drop(1.0, 2.0, Color::rgba(0.0, 0.0, 0.0, 0.2)),
        ]),
    );
    let painted = frame(&mut app);
    let shadows: Vec<_> = painted
        .quads
        .iter()
        .filter(|q| matches!(q.shape.kind, QuadKind::Shadow { .. }))
        .collect();
    assert_eq!(shadows.len(), 3, "{shadows:#?}");
    assert!(
        shadows[..2].iter().all(|q| q.shape.round_clip.is_none()),
        "the tile's own shadows fall outside its clip"
    );
    assert!(
        shadows[2].shape.round_clip.is_some(),
        "a child's shadow is still clipped by the tile"
    );
    let fill = painted
        .quads
        .iter()
        .find(|q| matches!(q.shape.kind, QuadKind::Fill) && q.color == Color::rgb(0.5, 0.5, 0.5))
        .expect("tile fill");
    assert!(
        fill.shape.round_clip.is_some(),
        "the tile's own fill is masked"
    );
}

#[test]
fn a_moved_node_takes_its_parents_clip_from_its_layer_not_its_shadow() {
    let (mut app, tile) = scene();
    let world = app.world_mut();
    let root = world.get::<rndr_core::Parent>(tile).unwrap().entity;
    world.insert(
        tile,
        Shadows(vec![Shadow::drop(
            4.0,
            8.0,
            Color::rgba(0.0, 0.0, 0.0, 0.3),
        )]),
    );
    let shadow_clip = |app: &mut App| {
        let painted = frame(app);
        let mut quads: Vec<_> = painted.quads.clone();
        for placed in &painted.draws {
            if let rndr_paint::Op::Quads(inner) = &placed.op {
                quads.extend(inner.iter().cloned());
            }
        }
        quads
            .into_iter()
            .find(|q| matches!(q.shape.kind, QuadKind::Shadow { .. }))
            .expect("shadow")
            .clip
    };
    let resting = shadow_clip(&mut app);
    let root_clip = *app.world().get::<rndr_core::Clip>(root).unwrap();
    assert_eq!(resting, root_clip, "resting: the parent clips it");
    app.world_mut().insert(
        tile,
        rndr_core::Transform {
            translate: [0.0, -30.0],
            ..rndr_core::Transform::IDENTITY
        },
    );
    let moved = shadow_clip(&mut app);
    assert_ne!(
        moved, root_clip,
        "moved: its layer clips it, after the move"
    );
    assert!(
        moved.w < root_clip.w,
        "bounded by the shadow itself: {moved:?}"
    );
}

#[test]
fn a_gradient_border_replaces_the_stroke_with_one_ring_band_per_stop_pair() {
    let (mut app, tile) = scene();
    let red = Color::rgb(1.0, 0.0, 0.0);
    let gold = Color::rgb(1.0, 0.8, 0.0);
    let blue = Color::rgb(0.0, 0.0, 1.0);
    let world = app.world_mut();
    world.insert(
        tile,
        Border {
            color: Color::rgb(0.0, 0.0, 0.0),
            width: 3.0,
        },
    );
    world.insert(tile, rndr_core::Corners([8.0; 4]));
    world.insert(
        tile,
        rndr_core::BorderGradient::new(rndr_core::Gradient::Conic {
            center: [0.5, 0.5],
            angle: 0.0,
            stops: vec![
                rndr_core::GradientStop::new(0.0, red),
                rndr_core::GradientStop::new(0.5, gold),
                rndr_core::GradientStop::new(1.0, blue),
            ],
        }),
    );
    let painted = frame(&mut app);
    assert!(painted.draws.is_empty(), "no path stroke for the border");
    let quads = &painted.quads;
    assert_eq!(quads.len(), 4, "{quads:#?}");
    let axis = BandAxis::Conic {
        center: [20.0, 20.0],
        angle: 0.0,
    };
    assert_eq!(quads[2].color, red);
    assert_eq!(
        quads[2].shape.kind,
        QuadKind::RingBand {
            widths: [3.0; 4],
            dash: [0.0; 2],
            band: Band {
                axis,
                range: [0.0, 0.5],
                to: gold,
                extend: [true, false],
            },
        }
    );
    assert_eq!(quads[3].color, gold);
    assert!(matches!(
        quads[3].shape.kind,
        QuadKind::RingBand {
            band: Band {
                range: [0.5, 1.0],
                extend: [false, true],
                ..
            },
            ..
        }
    ));
    assert_eq!(quads[3].shape.corners, Some([8.0; 4]));

    app.world_mut().remove::<rndr_core::BorderGradient>(tile);
    let solid = frame(&mut app);
    assert_eq!(solid.quads.len(), 3, "one solid ring comes back");
}
