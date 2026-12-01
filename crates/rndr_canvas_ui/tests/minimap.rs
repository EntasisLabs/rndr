//! The board overview: placement, projection and a bounded silhouette.
use rndr_canvas::*;
use rndr_canvas_ui::minimap::{self, MinimapTheme};
use rndr_core::Color;
use rndr_paint::Canvas;

fn rect(id: &str, x: f64, y: f64) -> Node {
    Node::new(
        id,
        Content::Shape {
            shape: ShapeKind::Rectangle,
            fill: "#ff0000".into(),
            stroke: "#000000".into(),
            stroke_width: 1.0,
            line: None,
        },
        Transform {
            x,
            y,
            width: 40.0,
            height: 30.0,
            rotation: 0.0,
        },
    )
}

const THEME: MinimapTheme = MinimapTheme {
    fill: Color::rgba(1.0, 1.0, 1.0, 1.0),
    border: Color::rgba(0.0, 0.0, 0.0, 0.2),
    content: Color::rgba(0.5, 0.5, 0.5, 1.0),
    view: Color::rgba(0.0, 0.4, 1.0, 1.0),
};

#[test]
fn the_map_needs_room_and_sits_in_the_bottom_right() {
    assert!(minimap::placement([300.0, 200.0]).is_none());
    let map = minimap::placement([1280.0, 800.0]).unwrap();
    assert_eq!(map.x + map.w, 1280.0 - minimap::MARGIN);
    assert_eq!(map.y + map.h, 800.0 - minimap::MARGIN);
}

#[test]
fn the_map_shows_content_and_view_and_maps_back() {
    let nodes = vec![rect("a", -2000.0, 0.0), rect("b", 3000.0, 1500.0)];
    let camera = Camera {
        pan_x: 0.0,
        pan_y: 0.0,
        zoom: 1.0,
    };
    let p = minimap::projection(&nodes, camera, [1280.0, 800.0]).unwrap();
    for at in [
        Vec2::new(-2000.0, 0.0),
        Vec2::new(3040.0, 1530.0),
        Vec2::new(640.0, 400.0),
    ] {
        let [x, y] = p.to_map(at);
        assert!(p.map.contains(x, y), "{at:?} is on the map");
        assert!(
            p.to_scene([x, y]).distance(at) < 0.05,
            "maps back within f32 rounding"
        );
    }
    assert_eq!(p.view, minimap::visible(camera, [1280.0, 800.0]));
}

#[test]
fn drawing_the_map_costs_the_same_for_any_number_of_nodes() {
    let camera = Camera {
        pan_x: 0.0,
        pan_y: 0.0,
        zoom: 1.0,
    };
    let commands = |n: usize| {
        let nodes: Vec<Node> = (0..n)
            .map(|i| {
                rect(
                    &format!("n{i}"),
                    (i % 100) as f64 * 60.0,
                    (i / 100) as f64 * 50.0,
                )
            })
            .collect();
        let p = minimap::projection(&nodes, camera, [1280.0, 800.0]).unwrap();
        let mut canvas = Canvas::new();
        minimap::paint(&mut canvas, &nodes, &p, THEME);
        canvas.into_scene().commands.len()
    };
    let few = commands(10);
    assert_eq!(commands(5000), few);
}
