//! What text a painted frame drew, and where it shows: after the slot's
//! scissor and camera, a transform of the painter's own, and a layer that
//! moves its finished group.

use rndr_core::{Color, Rect, TextStyle, World};
use rndr_paint::{Affine, Canvas, Frame, Placed, SceneLayer, TextSource};

fn say(canvas: &mut Canvas, world: &World, text: &str, at: [f32; 2]) {
    canvas.text(
        world,
        TextSource {
            text: text.into(),
            style: TextStyle {
                size: 12.0,
                ..Default::default()
            },
            spans: vec![],
            max_width: f32::INFINITY,
            origin: at,
            color: Color::WHITE,
        },
    );
}

fn frame(canvas: Canvas, slot: Rect) -> Frame {
    Frame {
        quads: vec![],
        slots: vec![],
        draws: canvas
            .finish_clipped(slot)
            .into_iter()
            .map(|op| Placed { z: 0, op })
            .collect(),
    }
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

#[test]
fn text_is_found_where_every_transform_and_layer_puts_it() {
    let world = World::new();
    let slot = Rect {
        x: 100.0,
        y: 50.0,
        w: 400.0,
        h: 300.0,
    };

    // A camera like the one a pan-zoom slot sets: the canvas origin at the
    // slot's corner.
    let camera = Affine::translate(slot.x, slot.y);
    let mut alone = Canvas::new();
    alone.set_camera(camera);
    say(&mut alone, &world, "Sam", [0.0, 0.0]);
    let base = frame(alone, slot).texts();
    assert_eq!(base.len(), 1);
    assert_eq!(base[0].text, "Sam");
    assert_eq!(base[0].opacity, 1.0);
    let at = base[0].bounds;
    assert!(
        at.x >= slot.x && at.y >= slot.y && at.x < slot.x + 12.0,
        "{at:?}"
    );
    assert!(at.w > 10.0 && at.h > 4.0, "{at:?}");

    let mut moved = Canvas::new();
    moved.set_camera(camera);
    moved.push_transform(Affine::scale(2.0).then(Affine::translate(30.0, 0.0)));
    moved.push_layer(SceneLayer {
        transform: Affine::translate(0.0, 40.0),
        ..SceneLayer::opacity(0.5)
    });
    say(&mut moved, &world, "Sam", [0.0, 0.0]);
    moved.pop_layer();
    moved.pop_transform();
    let texts = frame(moved, slot).texts();
    assert_eq!(texts.len(), 1);
    let b = texts[0].bounds;
    // Scaled about the canvas origin, moved right by the painter and down
    // by the layer.
    let x0 = slot.x + 30.0 + (at.x - slot.x) * 2.0;
    let y0 = slot.y + 40.0 + (at.y - slot.y) * 2.0;
    assert!(near(b.x, x0) && near(b.y, y0), "{b:?} from {at:?}");
    assert!(near(b.w, at.w * 2.0) && near(b.h, at.h * 2.0), "{b:?}");
    assert_eq!(texts[0].opacity, 0.5);
}

#[test]
fn text_in_a_transparent_layer_is_not_drawn() {
    let world = World::new();
    let mut canvas = Canvas::new();
    say(&mut canvas, &world, "shown", [0.0, 0.0]);
    canvas.push_layer(SceneLayer::opacity(0.0));
    say(&mut canvas, &world, "hidden", [0.0, 20.0]);
    canvas.pop_layer();
    say(&mut canvas, &world, "after", [0.0, 40.0]);
    let slot = Rect {
        x: 0.0,
        y: 0.0,
        w: 200.0,
        h: 100.0,
    };
    let texts: Vec<String> = frame(canvas, slot)
        .texts()
        .into_iter()
        .map(|t| t.text)
        .collect();
    assert_eq!(texts, ["shown", "after"]);
}
