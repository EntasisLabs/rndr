//! `GlassGroup` draws its material children as one slab; `CornerSmoothing`
//! reaches the quads and the glass geometry.

use rndr_core::{
    set_parent, App, BorderSides, Color, CornerSmoothing, Entity, GlassGroup, Layout, Material,
    Radius, Size, Transform, Viewport,
};
use rndr_paint::{frame, MaterialOp, Op};

fn sized(w: f32, h: f32) -> Layout {
    Layout {
        width: Size::Px(w),
        height: Size::Px(h),
        ..Layout::row()
    }
}

fn app() -> (App, Entity) {
    let mut app = App::new();
    app.world_mut().insert_resource(Viewport::new(300.0, 100.0));
    let root = app.world_mut().spawn((sized(300.0, 100.0),));
    (app, root)
}

fn materials(app: &mut App) -> Vec<MaterialOp> {
    frame(app)
        .draws
        .into_iter()
        .filter_map(|p| match p.op {
            Op::Material(op) => Some(op),
            _ => None,
        })
        .collect()
}

fn blob(app: &mut App, parent: Entity, size: f32) -> Entity {
    let w = app.world_mut();
    let e = w.spawn((sized(size, size), Radius(size / 2.), Material::glass()));
    set_parent(w, e, parent);
    e
}

#[test]
fn group_draws_one_slab_before_content_and_follows_motion() {
    let (mut app, root) = app();
    let group = app
        .world_mut()
        .spawn((sized(200.0, 60.0), GlassGroup::new(12.0)));
    set_parent(app.world_mut(), group, root);
    let a = blob(&mut app, group, 40.0);
    let b = blob(&mut app, group, 30.0);
    let label = app
        .world_mut()
        .spawn((sized(10.0, 10.0), Color::rgb(1.0, 0.0, 0.0)));
    set_parent(app.world_mut(), label, a);

    let ops = materials(&mut app);
    assert_eq!(ops.len(), 1, "participants are not drawn on their own");
    let slab = &ops[0];
    let parts: Vec<_> = slab.participants().collect();
    assert_eq!(parts.len(), 2);
    assert_eq!(slab.blend, 12.0);
    assert_eq!((parts[0].rect.w, parts[1].rect.w), (40.0, 30.0));
    assert_eq!(slab.bounds().w, 70.0);
    // Clipped by what clips the group, so the edge and shadow are not cut.
    assert_eq!(slab.clip.map(|c| c.w), Some(300.0));

    // The slab is recorded before the participants' content.
    let painted = frame(&mut app);
    let slab_z = painted
        .draws
        .iter()
        .find(|p| matches!(p.op, Op::Material(_)))
        .unwrap()
        .z as usize;
    let red = painted
        .quads
        .iter()
        .position(|q| q.color == Color::rgb(1.0, 0.0, 0.0))
        .unwrap();
    assert!(slab_z <= red);

    // A participant moved by motion moves its part of the slab.
    app.world_mut().insert(
        b,
        Transform {
            translate: [25.0, 0.0],
            ..Default::default()
        },
    );
    let moved = materials(&mut app);
    let parts: Vec<_> = moved[0].participants().collect();
    assert_eq!(parts[1].rect.x, 40.0 + 25.0);

    // Without the group each node draws alone again.
    app.world_mut().remove::<GlassGroup>(group);
    assert_eq!(materials(&mut app).len(), 2);
}

#[test]
fn group_merges_at_most_eight_and_draws_the_rest_alone() {
    let (mut app, root) = app();
    let group = app
        .world_mut()
        .spawn((sized(300.0, 60.0), GlassGroup::new(8.0)));
    set_parent(app.world_mut(), group, root);
    for _ in 0..10 {
        blob(&mut app, group, 20.0);
    }
    let ops = materials(&mut app);
    assert_eq!(ops[0].participants().count(), GlassGroup::MAX);
    assert_eq!(ops.len(), 1 + 10 - GlassGroup::MAX);
}

#[test]
fn corner_smoothing_reaches_fill_border_and_glass() {
    let (mut app, root) = app();
    let w = app.world_mut();
    let tile = w.spawn((
        sized(60.0, 60.0),
        Radius(16.0),
        Color::rgb(0.2, 0.3, 0.4),
        CornerSmoothing::CONTINUOUS,
    ));
    w.insert(tile, BorderSides::uniform(Color::rgb(1.0, 1.0, 1.0), 1.0));
    set_parent(w, tile, root);
    let glass = w.spawn((
        sized(60.0, 60.0),
        Radius(16.0),
        CornerSmoothing(0.8),
        Material::glass(),
    ));
    set_parent(w, glass, root);
    let plain = w.spawn((sized(20.0, 20.0), Radius(4.0), Color::rgb(0.0, 0.0, 0.0)));
    set_parent(w, plain, root);

    let painted = frame(&mut app);
    let smoothed: Vec<_> = painted
        .quads
        .iter()
        .filter(|q| q.shape.smoothing > 0.0)
        .collect();
    assert_eq!(smoothed.len(), 2, "the tile's fill and border ring");
    assert!(smoothed.iter().all(|q| q.shape.smoothing == 0.6));
    assert!(painted
        .quads
        .iter()
        .any(|q| q.color == Color::rgb(0.0, 0.0, 0.0) && q.shape.smoothing == 0.0));
    assert_eq!(materials(&mut app)[0].geometry.smoothing, 0.8);
}

#[test]
fn elevated_glass_takes_its_height_and_casts_no_extra_box_shadow() {
    let (mut app, root) = app();
    let g = blob(&mut app, root, 60.0);
    app.world_mut().insert(g, rndr_core::light::Elevation(30.0));
    app.update();
    let ops = materials(&mut app);
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0].optics.elevation, 30.0);
    // Glass shadows itself: no derived box-shadow quads for this node.
    let f = frame(&mut app);
    let shadow_quads = f
        .quads
        .iter()
        .filter(|q| matches!(q.shape.kind, rndr_paint::QuadKind::Shadow { .. }))
        .count();
    assert_eq!(shadow_quads, 0);
}

#[test]
fn glass_inside_a_group_is_drawn_before_it_with_its_fade_and_move() {
    let (mut app, root) = app();
    let group = app.world_mut().spawn((
        sized(300.0, 100.0),
        rndr_core::Opacity(0.5),
        rndr_core::Blur(4.0),
        Transform {
            translate: [20.0, 0.0],
            ..Transform::default()
        },
    ));
    set_parent(app.world_mut(), group, root);
    blob(&mut app, group, 60.0);
    app.update();
    let draws = frame(&mut app).draws;
    let glass = draws
        .iter()
        .position(|p| matches!(p.op, Op::Material(_)))
        .expect("glass drawn");
    let push = draws
        .iter()
        .position(|p| matches!(p.op, Op::PushLayer(_)))
        .expect("group layer");
    assert!(glass < push, "glass comes before the group's layer");
    let Op::Material(m) = &draws[glass].op else {
        unreachable!()
    };
    assert_eq!(m.opacity, 0.5, "fades with the group");
    assert_eq!(m.geometry.rect.x, 20.0, "moves with the group");
}
