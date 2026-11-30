//! Built-in effects become effect slots at the right depth, held still under
//! reduced motion, and keep frames coming only while they move.
use rndr_core::fx::{Glow, Grain, MeshGradient, Shimmer};
use rndr_core::motion::MotionSettings;
use rndr_core::*;
use rndr_paint::{frame, Op};

fn app() -> (App, Entity, Entity, Entity) {
    let mut app = App::new();
    app.world_mut().insert_resource(Viewport::new(200., 120.));
    let w = app.world_mut();
    let root = w.spawn((Layout {
        width: Size::Fill,
        height: Size::Fill,
        padding: 30.,
        ..Layout::column()
    },));
    let card = w.spawn((
        Layout {
            width: Size::Px(100.),
            height: Size::Px(50.),
            ..Layout::column()
        },
        Radius(12.),
        Color::rgb(0.2, 0.2, 0.2),
        Glow::new(Color::rgb(0., 0., 1.)).pulsing(),
        Shimmer::new(Color::rgb(1., 1., 1.)),
        Grain::new(0.1),
    ));
    set_parent(w, card, root);
    let child = w.spawn((
        Layout {
            width: Size::Px(20.),
            height: Size::Px(20.),
            ..Layout::column()
        },
        Color::rgb(1., 0., 0.),
    ));
    set_parent(w, child, card);
    (app, root, card, child)
}

/// (id, z, data) of one built-in effect slot.
type Slot = (u64, u32, [f32; 4]);

/// The built-in effect slots, plus the quad indices of the card fill and child.
fn slots(app: &mut App) -> (Vec<Slot>, usize, usize) {
    let f = frame(app);
    let fill = f
        .quads
        .iter()
        .position(|q| q.color == Color::rgb(0.2, 0.2, 0.2))
        .unwrap();
    let child = f
        .quads
        .iter()
        .position(|q| q.color == Color::rgb(1., 0., 0.))
        .unwrap();
    let slots = f
        .draws
        .iter()
        .filter_map(|p| match &p.op {
            Op::EffectSlot(s) if fx::RESERVED.contains(&s.id) => Some((s.id, p.z, s.data)),
            _ => None,
        })
        .collect();
    (slots, fill, child)
}

#[test]
fn effects_are_slots_at_their_depth_with_the_node_corner() {
    let (mut app, ..) = app();
    let (slots, fill, child) = slots(&mut app);
    let z = |id| slots.iter().find(|s| s.0 == id).unwrap().1 as usize;
    assert!(z(fx::GLOW) <= fill, "glow behind the fill");
    assert!(
        z(fx::SHIMMER) > fill && z(fx::SHIMMER) <= child,
        "shimmer over fill, under children"
    );
    assert!(z(fx::GRAIN) > child, "grain over the children");
    // Radius 12 in sixteenths, packed over the smoothing (none): rndr_core::fx::Drawn.
    assert!(
        slots.iter().all(|s| s.2[2] == 12.0 * 256.0),
        "corner radius"
    );
}

#[test]
fn reduced_motion_holds_effects_still_and_stops_frames() {
    let (mut app, _, card, _) = app();
    app.update();
    assert!(effects_animating(app.world()), "pulse and shimmer move");
    app.world_mut().insert_resource(MotionSettings {
        reduced_motion: true,
        ..Default::default()
    });
    let (slots, ..) = slots(&mut app);
    let data = |id| slots.iter().find(|s| s.0 == id).unwrap().2;
    assert!(data(fx::GLOW)[3] > 0.0, "no pulse");
    assert!(data(fx::SHIMMER)[1] < 0.0, "still shimmer");
    assert!(!effects_animating(app.world()));
    // A still mesh and grain never ask for frames.
    app.world_mut().insert_resource(MotionSettings::default());
    let w = app.world_mut();
    w.remove::<Glow>(card);
    w.remove::<Shimmer>(card);
    w.insert(card, MeshGradient::new([Color::rgb(1., 0., 0.); 3]));
    app.update();
    assert!(!effects_animating(app.world()));
}
