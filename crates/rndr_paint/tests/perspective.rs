//! A [`rndr_core::Perspective`] turn makes its subtree one layer composited
//! through [`rndr_paint::SceneLayer::projection`]: the turn first, then the
//! entity's [`Transform`], in the space the group is composited in. An
//! enclosing group's own map applies to the finished group, so the layer
//! stack composes ancestors.

use rndr_core::homography::{mul, project};
use rndr_core::{
    set_parent, App, Backface, Clip, Color, Entity, Label, Layout, Perspective, Rect, Size,
    Transform, Viewport,
};
use rndr_paint::{frame, Affine, ClipShape, Frame, Op, SceneLayer};

fn boxed(app: &mut App, w: f32, h: f32, color: Color) -> Entity {
    app.world_mut().spawn((
        Layout {
            width: Size::Px(w),
            height: Size::Px(h),
            padding: 10.0,
            ..Layout::row()
        },
        color,
    ))
}

// Root, a 120x80 parent, a 60x40 card in it, and a label in the card.
fn scene() -> (App, Entity, Entity, Entity) {
    let mut app = App::new();
    app.world_mut().insert_resource(Viewport::new(200.0, 100.0));
    let root = boxed(&mut app, 200.0, 100.0, Color::rgb(1.0, 1.0, 1.0));
    let parent = boxed(&mut app, 120.0, 80.0, Color::rgb(0.0, 1.0, 0.0));
    let card = boxed(&mut app, 60.0, 40.0, Color::rgb(1.0, 0.0, 0.0));
    let label = app.world_mut().spawn((Label::new("Hi"),));
    set_parent(app.world_mut(), parent, root);
    set_parent(app.world_mut(), card, parent);
    set_parent(app.world_mut(), label, card);
    (app, root, parent, card)
}

fn layers(painted: &Frame) -> Vec<&SceneLayer> {
    painted
        .draws
        .iter()
        .filter_map(|placed| match &placed.op {
            Op::PushLayer(layer) => Some(layer),
            _ => None,
        })
        .collect()
}

fn affine3(m: [f32; 6]) -> [f32; 9] {
    [m[0], m[2], m[4], m[1], m[3], m[5], 0.0, 0.0, 1.0]
}

fn close(a: [f32; 2], b: [f32; 2]) -> bool {
    (a[0] - b[0]).abs() < 1.0e-3 && (a[1] - b[1]).abs() < 1.0e-3
}

#[test]
fn identity_turn_stays_on_the_quad_path() {
    let (mut app, _, _, card) = scene();
    app.world_mut().insert(card, Perspective::FLAT);
    let painted = frame(&mut app);
    assert!(layers(&painted).is_empty());
}

#[test]
fn a_turn_gets_a_layer_with_its_homography_inside_the_parent_clip() {
    let (mut app, _, parent, card) = scene();
    let turn = Perspective::rotate_y(0.6);
    app.world_mut().insert(card, turn);
    let painted = frame(&mut app);
    let rect = *app.world().get::<Rect>(card).unwrap();
    let clip = *app.world().get::<Clip>(parent).unwrap();
    let found = layers(&painted);
    assert_eq!(found.len(), 1);
    let layer = found[0];
    assert_eq!(layer.transform, Affine::IDENTITY);
    assert_eq!(layer.projection, Some(turn.homography(rect)));
    assert_eq!(layer.opacity, 1.0);
    let Some(ClipShape::Scissor(scissor)) = &layer.clip else {
        panic!("expected the parent scissor, got {:?}", layer.clip);
    };
    assert_eq!(
        [scissor.x, scissor.y, scissor.w, scissor.h],
        [clip.x, clip.y, clip.w, clip.h]
    );
}

#[test]
fn the_transform_applies_after_the_turn() {
    let (mut app, _, _, card) = scene();
    let turn = Perspective::rotate_x(0.5);
    let transform = Transform::scale(2.0).with_origin(0.0, 0.0);
    app.world_mut().insert(card, turn);
    app.world_mut().insert(card, transform);
    let painted = frame(&mut app);
    let rect = *app.world().get::<Rect>(card).unwrap();
    let h = layers(&painted)[0].projection.expect("projected");
    let corner = [rect.x + rect.w, rect.y];
    let turned = project(turn.homography(rect), corner).unwrap();
    let want = rndr_paint::Affine {
        m: transform.matrix(rect),
    }
    .transform_point(turned);
    assert!(close(project(h, corner).unwrap(), want));
}

#[test]
fn a_turned_card_in_a_scaled_parent_composes_through_the_layer_stack() {
    let (mut app, _, parent, card) = scene();
    let turn = Perspective::rotate_y(0.7);
    let scale = Transform::scale(0.5);
    app.world_mut().insert(card, turn);
    app.world_mut().insert(parent, scale);
    let painted = frame(&mut app);
    let card_rect = *app.world().get::<Rect>(card).unwrap();
    let parent_rect = *app.world().get::<Rect>(parent).unwrap();
    let found = layers(&painted);
    assert_eq!(
        found.len(),
        2,
        "the parent's layer, then the card's inside it"
    );
    assert_eq!(found[0].transform.m, scale.matrix(parent_rect));
    assert!(found[0].projection.is_none());
    // The card's own map stays local; the stack is the screen map.
    assert_eq!(found[1].projection, Some(turn.homography(card_rect)));
    let screen = mul(affine3(found[0].transform.m), found[1].projection.unwrap());
    let corner = [card_rect.x, card_rect.y];
    let by_hand = rndr_paint::Affine {
        m: scale.matrix(parent_rect),
    }
    .transform_point(project(turn.homography(card_rect), corner).unwrap());
    assert!(close(project(screen, corner).unwrap(), by_hand));
}

#[test]
fn a_turned_card_in_a_turned_parent_nests_two_projections() {
    let (mut app, _, parent, card) = scene();
    app.world_mut().insert(card, Perspective::rotate_y(0.4));
    app.world_mut().insert(parent, Perspective::rotate_x(0.3));
    let painted = frame(&mut app);
    let found = layers(&painted);
    assert_eq!(found.len(), 2);
    assert!(found.iter().all(|layer| layer.projection.is_some()));
}

#[test]
fn a_hidden_backface_turned_away_paints_nothing_for_the_subtree() {
    let (mut app, _, _, card) = scene();
    let away = Perspective::rotate_y(2.0).with_backface(Backface::Hidden);
    app.world_mut().insert(card, away);
    let painted = frame(&mut app);
    assert!(layers(&painted).is_empty());
    assert_eq!(painted.quads.len(), 2, "only the root and the parent");
    // Facing the viewer it draws.
    app.world_mut().insert(
        card,
        Perspective::rotate_y(0.5).with_backface(Backface::Hidden),
    );
    assert_eq!(layers(&frame(&mut app)).len(), 1);
    // A visible backface draws turned away too.
    app.world_mut().insert(card, Perspective::rotate_y(2.0));
    assert_eq!(layers(&frame(&mut app)).len(), 1);
}
