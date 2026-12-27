//! What is drawn over the 3D picture: the selection's outline and its handles.

use rndr_core::{Color, World};
use rndr_motion::glam::Vec3;
use rndr_motion::{Cube, Gizmo, Tool, View};
use rndr_paint::{Canvas, Cap, FillRule, Join, Path, Stroke};
use rndr_ui::{Token, UiTheme};

pub fn draw(
    world: &World,
    canvas: &mut Canvas,
    view: View,
    cube: &Cube,
    tool: Option<Tool>,
    active: Option<usize>,
) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    for [from, to] in outline(cube, view) {
        let pen = Stroke::solid(2.0).with_cap(Cap::Round);
        canvas.stroke(Path::line(from, to), theme.color(Token::Focus), pen);
    }
    let Some(tool) = tool else {
        return;
    };
    let hues = [Token::HueRed, Token::HueGreen, Token::HueBlue];
    for (axis, points) in Gizmo::new(tool, cube, view).lines().iter().enumerate() {
        let color = theme.color(hues[axis]);
        let width = if active == Some(axis) { 5.0 } else { 3.0 };
        handle(canvas, points, color, width, tool);
    }
}

fn handle(canvas: &mut Canvas, points: &[[f32; 2]], color: Color, width: f32, tool: Tool) {
    let [first, .., before, tip] = points else {
        if let [from, tip] = points {
            handle(canvas, &[*from, *from, *tip], color, width, tool);
        }
        return;
    };
    let mut path = Path::builder();
    path.move_to(*first);
    for point in &points[1..] {
        path.line_to(*point);
    }
    let pen = Stroke::solid(width)
        .with_cap(Cap::Round)
        .with_join(Join::Round);
    canvas.stroke(path.build(), color, pen);
    let (dx, dy) = (tip[0] - before[0], tip[1] - before[1]);
    let long = dx.hypot(dy).max(1e-3);
    let along = [dx / long, dy / long];
    let point = |forward: f32, side: f32| {
        [
            tip[0] + along[0] * forward - along[1] * side,
            tip[1] + along[1] * forward + along[0] * side,
        ]
    };
    let half = 3.0 + width;
    let head = match tool {
        Tool::Move => vec![
            point(half * 1.6, 0.0),
            point(-half * 0.4, half),
            point(-half * 0.4, -half),
        ],
        Tool::Scale => vec![
            point(half, half),
            point(half, -half),
            point(-half, -half),
            point(-half, half),
        ],
        Tool::Rotate => return,
    };
    canvas.fill(Path::polygon(&head), color, FillRule::NonZero);
}

/// The edges between a side that can be seen and one that can't.
fn outline(cube: &Cube, view: View) -> Vec<[[f32; 2]; 2]> {
    let model = cube.model();
    let eye = model.inverse().transform_point3(view.camera.eye());
    let mut edges = Vec::new();
    for axis in 0..3 {
        let (across, up) = ((axis + 1) % 3, (axis + 2) % 3);
        for (a, b) in [(-0.5, -0.5), (-0.5, 0.5), (0.5, -0.5), (0.5, 0.5)] {
            // Each edge joins two sides. A side is seen when the eye is past it.
            let seen = |axis: usize, side: f32| (eye[axis] - side) * side > 0.0;
            if seen(across, a) == seen(up, b) {
                continue;
            }
            let ends = [-0.5, 0.5].map(|end| {
                let mut corner = Vec3::ZERO;
                (corner[axis], corner[across], corner[up]) = (end, a, b);
                view.project(model.transform_point3(corner))
            });
            if let [Some(from), Some(to)] = ends {
                edges.push([from, to]);
            }
        }
    }
    edges
}
