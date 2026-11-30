//! `ArcStroke` paints one stroked path, and nothing when there is no arc.
use rndr_core::{set_parent, App, ArcStroke, Color, Layout, Size, Viewport};
use rndr_paint::{frame, Op};

fn strokes(sweep: f32, width: f32) -> usize {
    let mut app = App::new();
    app.world_mut().insert_resource(Viewport::new(100., 100.));
    let root = app.world_mut().spawn((Layout::column(),));
    let ring = app.world_mut().spawn((
        Layout {
            width: Size::Px(40.),
            height: Size::Px(40.),
            ..Layout::column()
        },
        ArcStroke {
            start: 0.1,
            sweep,
            width,
            color: Color::rgb(1., 0., 0.),
        },
    ));
    set_parent(app.world_mut(), ring, root);
    frame(&mut app)
        .draws
        .iter()
        .filter(|p| matches!(&p.op, Op::Path(op) if op.stroke.is_some()))
        .count()
}

#[test]
fn arcs_paint_one_stroke_and_empty_arcs_paint_nothing() {
    assert_eq!(strokes(0.35, 4.), 1);
    assert_eq!(strokes(1.0, 4.), 1, "full circle");
    assert_eq!(strokes(3.0, 4.), 1, "clamped to a full circle");
    assert_eq!(strokes(0.0, 4.), 0);
    assert_eq!(strokes(0.5, 0.), 0);
    assert_eq!(strokes(0.5, f32::NAN), 0);
}
