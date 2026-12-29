//! What is drawn over the 3D picture: the selection's outline, its handles, and
//! what a video leaves out.

use rndr_core::{Color, Rect, World};
use rndr_motion::glam::Vec3;
use rndr_motion::{Cube, Gizmo, Placed, Shape, Tool, View};
use rndr_paint::{Canvas, Cap, FillRule, Join, Path, Stroke};
use rndr_ui::{Token, UiTheme};

use crate::modeling::Marks;

/// The outlines of what is selected. What only comes along has a faint one.
pub fn selection(world: &World, canvas: &mut Canvas, view: View, cubes: &[(Cube, bool)]) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let color = theme.color(Token::Focus);
    for (cube, own) in cubes {
        let (width, a) = if *own { (2.0, color.a) } else { (1.0, 0.55) };
        for [from, to] in outline(cube, view) {
            let pen = Stroke::solid(width).with_cap(Cap::Round);
            canvas.stroke(Path::line(from, to), Color { a, ..color }, pen);
        }
    }
}

/// The box that is being drawn around things to select them.
pub fn band(world: &World, canvas: &mut Canvas, [from, to]: [[f32; 2]; 2]) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let color = theme.color(Token::Focus);
    let inside = Rect {
        x: from[0].min(to[0]),
        y: from[1].min(to[1]),
        w: (to[0] - from[0]).abs(),
        h: (to[1] - from[1]).abs(),
    };
    let path = Path::round_rect(inside, 0.0);
    canvas.fill(path.clone(), Color { a: 0.15, ..color }, FillRule::NonZero);
    canvas.stroke(path, color, Stroke::solid(1.0));
}

/// The bones of whoever is made, each a line to what it hangs from. Faint ones don't hide
/// what is painted.
pub fn bones(
    world: &World,
    canvas: &mut Canvas,
    view: View,
    bones: impl Iterator<Item = (Vec3, Option<Vec3>, bool)>,
    faint: bool,
    size: f32,
) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let a = if faint { 0.35 } else { 0.9 };
    let plain = theme.color(Token::Canvas);
    let mut all: Vec<_> = bones.collect();
    // The one that is picked goes over all others.
    all.sort_by_key(|(_, _, picked)| *picked);
    for (at, on, picked) in all {
        let Some(at) = view.project(at) else {
            continue;
        };
        let a = if picked { 1.0 } else { a };
        let edge = theme.color(if picked { Token::Focus } else { Token::HueBlue });
        let edge = Color { a, ..edge };
        if let Some(on) = on.and_then(|on| view.project(on)) {
            let pen = Stroke::solid(if picked { 3.0 } else { 1.5 }).with_cap(Cap::Round);
            canvas.stroke(Path::line(on, at), edge, pen);
        }
        let dot = crate::sun::circle(at, if picked { size * 1.4 } else { size });
        let inside = if picked { edge } else { Color { a, ..plain } };
        canvas.fill(dot.clone(), inside, FillRule::NonZero);
        canvas.stroke(dot, edge, Stroke::solid(1.5));
    }
}

/// How far a brush reaches around `at`.
pub fn ring(world: &World, canvas: &mut Canvas, view: View, at: Vec3, radius: f32) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let (_, way) = view.camera.ray([0.5; 2], view.aspect());
    let side = way.cross(Vec3::Y).normalize_or(Vec3::X) * radius;
    if let (Some(middle), Some(edge)) = (view.project(at), view.project(at + side)) {
        let far = (edge[0] - middle[0]).hypot(edge[1] - middle[1]);
        let ring = crate::sun::circle(middle, far);
        canvas.stroke(ring, theme.color(Token::Focus), Stroke::solid(2.0));
    }
}

/// The handles, and the point that things turn about.
pub fn handles(
    world: &World,
    canvas: &mut Canvas,
    view: View,
    placed: &Placed,
    tool: Option<Tool>,
    active: Option<usize>,
    prints: bool,
) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let Some(tool) = tool else {
        return;
    };
    let mut hues = [Token::HueRed, Token::HueGreen, Token::HueBlue];
    if prints {
        // What goes up is Z there.
        hues.swap(1, 2);
    }
    for (axis, points) in Gizmo::new(tool, placed, view).lines().iter().enumerate() {
        let color = theme.color(hues[axis]);
        let width = if active == Some(axis) { 5.0 } else { 3.0 };
        handle(canvas, points, color, width, tool);
    }
    // The point it turns about.
    if let Some(joint) = view.project(placed.joint) {
        // It can be pulled too.
        let held = active == Some(Gizmo::MIDDLE);
        let dot = crate::sun::circle(joint, if held { 7.0 } else { 5.0 });
        let inside = theme.color(if held { Token::Focus } else { Token::Canvas });
        canvas.fill(dot.clone(), inside, FillRule::NonZero);
        canvas.stroke(dot, theme.color(Token::Focus), Stroke::solid(2.0));
    }
}

/// Shade what a video of this size leaves out. It has the view's full height,
/// unless `fit` makes all of its width fit too.
pub fn frame(world: &World, canvas: &mut Canvas, view: [f32; 2], video: [u32; 2], fit: bool) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let [width, height] = view;
    let aspect = video[0] as f32 / video[1] as f32;
    let side = (width - height * aspect) / 2.0;
    let above = (height - width / aspect) / 2.0;
    // What is left out, and its edge along the video.
    let parts = if side > 0.0 {
        [0.0, width - side].map(|x| {
            let edge = if x > 0.0 { x } else { side };
            ([x, 0.0, side, height], [[edge, 0.0], [edge, height]])
        })
    } else if fit && above > 0.0 {
        [0.0, height - above].map(|y| {
            let edge = if y > 0.0 { y } else { above };
            ([0.0, y, width, above], [[0.0, edge], [width, edge]])
        })
    } else {
        return;
    };
    let shade = Color {
        a: 0.75,
        ..theme.color(Token::Canvas)
    };
    for ([x, y, w, h], [from, to]) in parts {
        let out = Rect { x, y, w, h };
        canvas.fill(Path::round_rect(out, 0.0), shade, FillRule::NonZero);
        canvas.stroke(
            Path::line(from, to),
            theme.color(Token::Secondary),
            Stroke::solid(1.0),
        );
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

/// The edges between a side that can be seen and one that can't, or the outer
/// edge of a shape that isn't a box.
fn outline(cube: &Cube, view: View) -> Vec<[[f32; 2]; 2]> {
    let model = cube.model();
    let eye = model.inverse().transform_point3(view.camera.eye());
    let mut edges = Vec::new();
    let round = match &cube.shape {
        Shape::Made(form) => {
            let lines = form.outline(eye).into_iter();
            let shown = |at| view.project(model.transform_point3(at));
            let lines = lines.map(|[from, to]| Some([shown(from)?, shown(to)?]));
            return lines.flatten().collect();
        }
        Shape::Cube | Shape::Bone => None,
        // Where the view just touches the ball.
        Shape::Sphere => {
            let far = eye.length_squared();
            let across = eye.any_orthogonal_vector().normalize_or_zero();
            let up = eye.cross(across).normalize_or_zero();
            let radius = (0.25 - 0.0625 / far).max(0.0).sqrt();
            Some(circle(|cos, sin| {
                eye * (0.25 / far) + (across * cos + up * sin) * radius
            }))
        }
        Shape::Cylinder => {
            let end = |y| circle(move |cos, sin| Vec3::new(cos * 0.5, y, sin * 0.5));
            Some([end(0.5), end(-0.5)].concat())
        }
        Shape::Plane => {
            let corners = [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)];
            Some(corners.map(|(x, z)| Vec3::new(x, 0.0, z)).to_vec())
        }
    };
    if let Some(points) = round {
        let shown = points
            .iter()
            .map(|p| view.project(model.transform_point3(*p)));
        // As for a box, an edge that goes behind the viewer is left out.
        let Some(shown) = shown.collect::<Option<Vec<_>>>() else {
            return edges;
        };
        let around = hull(shown);
        for (at, from) in around.iter().enumerate() {
            edges.push([*from, around[(at + 1) % around.len()]]);
        }
        return edges;
    }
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

fn circle(at: impl Fn(f32, f32) -> Vec3) -> Vec<Vec3> {
    let turn = std::f32::consts::TAU / 64.0;
    let points = (0..64).map(|i| (i as f32 * turn).sin_cos());
    points.map(|(sin, cos)| at(cos, sin)).collect()
}

/// The outermost points, in order around. No shape has a dent, so that is its
/// outline.
fn hull(mut points: Vec<[f32; 2]>) -> Vec<[f32; 2]> {
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    let half = |points: &mut dyn Iterator<Item = [f32; 2]>| {
        let mut line: Vec<[f32; 2]> = Vec::new();
        for c in points {
            while let [.., a, b] = line[..] {
                let turn = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
                if turn > 0.0 {
                    break;
                }
                line.pop();
            }
            line.push(c);
        }
        line.pop();
        line
    };
    let mut around = half(&mut points.iter().copied());
    around.extend(half(&mut points.iter().rev().copied()));
    around
}

/// The side, the edges and the cross-sections of what is modeled.
pub fn marks(world: &World, canvas: &mut Canvas, view: View, marks: &Marks) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let color = theme.color(Token::Focus);
    let eye = view.camera.eye();
    let mut sides = Path::builder();
    for corners in &marks.sides {
        let [a, b, c] = *corners;
        if (b - a).cross(c - a).dot(eye - a) <= 0.0 {
            continue;
        }
        if let [Some(a), Some(b), Some(c)] = corners.map(|at| view.project(at)) {
            sides.move_to(a);
            sides.line_to(b);
            sides.line_to(c);
            sides.close();
        }
    }
    let faint = |a: f32| Color { a, ..color };
    canvas.fill(sides.build(), faint(0.3), FillRule::NonZero);
    let mut line = |line: &[Vec3], color: Color, width: f32| {
        let mut path = Path::builder();
        let mut goes_on = false;
        for at in line {
            match view.project(*at) {
                Some(at) if goes_on => path.line_to(at),
                Some(at) => path.move_to(at),
                None => {
                    goes_on = false;
                    continue;
                }
            };
            goes_on = true;
        }
        let pen = Stroke::solid(width)
            .with_cap(Cap::Round)
            .with_join(Join::Round);
        canvas.stroke(path.build(), color, pen);
    };
    for (points, is_over) in &marks.lines {
        line(
            points,
            faint(if *is_over { 1.0 } else { 0.6 }),
            if *is_over { 4.0 } else { 2.0 },
        );
    }
    let Some(ribs) = &marks.ribs else {
        return;
    };
    for (points, picked) in &ribs.lines {
        line(points, faint(if *picked { 1.0 } else { 0.55 }), 2.0);
    }
    for (at, picked) in &ribs.dots {
        let Some(at) = view.project(*at) else {
            continue;
        };
        let dot = crate::sun::circle(at, if *picked { 6.5 } else { 4.5 });
        let inside = if *picked {
            color
        } else {
            theme.color(Token::Canvas)
        };
        canvas.fill(dot.clone(), inside, FillRule::NonZero);
        canvas.stroke(dot, color, Stroke::solid(2.0));
    }
}
