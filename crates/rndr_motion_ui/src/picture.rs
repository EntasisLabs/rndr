//! Small pictures of things, for the library and the starting points.

use rndr_core::Color;
use rndr_motion::glam::Vec3;
use rndr_motion::{Cube, Document, OrbitCamera, Shape, View};
use rndr_paint::{Canvas, FillRule, Join, Path, Stroke};

/// Where the light comes from.
const LIGHT: Vec3 = Vec3::new(0.35, 0.85, 0.5);
/// How many corners round things have.
const ROUND: usize = 18;
/// As low as this, something flat is what the rest stands on.
const GROUND: f32 = 0.2;
/// The size of the view that it is seen in, before it is made to fit.
const SEEN: f32 = 100.0;

/// The sides of a scene that face us, the furthest first.
#[derive(Clone, Debug, Default)]
pub struct Picture {
    /// Corners from -1 to 1 on the longer way, with the middle of all of it at 0.
    sides: Vec<(Vec<[f32; 2]>, Color)>,
}

impl Picture {
    /// What `document` looks like from the front, above and a little to the right.
    pub fn of(document: &Document) -> Self {
        let ids: Vec<_> = document.objects().iter().map(|o| o.id()).collect();
        let Some([low, high]) = document.bounds(&ids, 0.0) else {
            return Self::default();
        };
        let camera = OrbitCamera {
            target: (low + high) * 0.5,
            yaw: 0.6,
            pitch: 0.45,
            distance: (high - low).length() * 3.0,
            ..OrbitCamera::default()
        };
        let view = View {
            camera,
            size: [SEEN; 2],
        };
        let eye = camera.eye();
        let prints = document.printer().is_some() || document.objects().iter().any(|o| o.hole);
        let mut sides: Vec<(i32, f32, Vec<Vec3>, Color)> = Vec::new();
        for cube in &crate::printing::cut(document, camera) {
            // A large floor would be in front of what stands at its back.
            let is_ground = cube.position.y + cube.scale.y * 0.5 < GROUND;
            // What is printed is small and flat, and one thing is on top of another.
            let layer = if prints {
                ((cube.position.y - cube.scale.y * 0.5) * 100.0).round() as i32
            } else {
                -i32::from(is_ground)
            };
            for (corners, out) in faces(cube) {
                let middle = corners.iter().sum::<Vec3>() / corners.len() as f32;
                if out.dot(eye - middle) <= 0.0 {
                    continue;
                }
                let light = 0.62 + 0.42 * out.dot(LIGHT.normalize()).max(0.0);
                let [r, g, b] = [cube.color.r, cube.color.g, cube.color.b];
                let color = Color::rgb(
                    // design-lint: Shades a thing in the scene.
                    (r * light).min(1.0),
                    (g * light).min(1.0),
                    (b * light).min(1.0),
                );
                sides.push((layer, eye.distance(middle), corners, color));
            }
        }
        sides.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.total_cmp(&a.1)));
        let mut seen: Vec<(Vec<[f32; 2]>, Color)> = sides
            .into_iter()
            .filter_map(|(_, _, corners, color)| {
                let corners = corners.into_iter().map(|at| view.project(at));
                Some((corners.collect::<Option<Vec<_>>>()?, color))
            })
            .collect();
        let all = || seen.iter().flat_map(|(corners, _)| corners.iter());
        let ends = [0, 1].map(|way| {
            all().fold([f32::MAX, f32::MIN], |[low, high], at| {
                [low.min(at[way]), high.max(at[way])]
            })
        });
        let middle = ends.map(|[low, high]| (low + high) * 0.5);
        let half = ends.map(|[low, high]| (high - low) * 0.5);
        let half = half[0].max(half[1]).max(1e-6);
        for at in seen.iter_mut().flat_map(|(corners, _)| corners.iter_mut()) {
            *at = [0, 1].map(|way| (at[way] - middle[way]) / half);
        }
        Self { sides: seen }
    }

    /// Draw it in the middle of a canvas of this `size`, as large as fits with `edge`
    /// around it.
    pub fn draw(&self, canvas: &mut Canvas, size: [f32; 2], edge: f32) {
        let half = (size[0].min(size[1]) * 0.5 - edge).max(1.0);
        // A wide one can use the room at its sides.
        let wide = (size[0] * 0.5 - edge).max(1.0);
        let reach = |way: usize| {
            let all = self.sides.iter().flat_map(|(corners, _)| corners.iter());
            all.fold(1e-6_f32, |most, at| most.max(at[way].abs()))
        };
        let times = (wide / reach(0)).min(half / reach(1));
        for (corners, color) in &self.sides {
            let corners: Vec<[f32; 2]> = corners
                .iter()
                .map(|at| [0, 1].map(|way| size[way] * 0.5 + at[way] * times))
                .collect();
            let side = Path::polygon(&corners);
            canvas.fill(side.clone(), *color, FillRule::NonZero);
            // Or the panel would show between two sides that meet.
            let pen = Stroke::solid(0.6).with_join(Join::Round);
            canvas.stroke(side, *color, pen);
        }
    }
}

/// The sides of `cube` in the scene, each with the way it faces.
fn faces(cube: &Cube) -> Vec<(Vec<Vec3>, Vec3)> {
    let model = cube.model();
    let around = |step: usize| (step as f32 / ROUND as f32 * std::f32::consts::TAU).sin_cos();
    let shapes: Vec<Vec<Vec3>> = match &cube.shape {
        Shape::Made(form) => form.rough().iter().map(|side| side.to_vec()).collect(),
        Shape::Plane => {
            let corners = [[-0.5, 0.5], [0.5, 0.5], [0.5, -0.5], [-0.5, -0.5]];
            vec![corners.map(|[x, z]| Vec3::new(x, 0.0, z)).into()]
        }
        Shape::Cylinder => {
            let edge = |step, y| {
                let (sin, cos) = around(step);
                Vec3::new(sin * 0.5, y, cos * 0.5)
            };
            let sides = (0..ROUND).map(|at| {
                vec![
                    edge(at, -0.5),
                    edge(at + 1, -0.5),
                    edge(at + 1, 0.5),
                    edge(at, 0.5),
                ]
            });
            let top = (0..ROUND).map(|at| edge(at, 0.5)).collect();
            let bottom = (0..ROUND).rev().map(|at| edge(at, -0.5)).collect();
            sides.chain([top, bottom]).collect()
        }
        Shape::Sphere => {
            let rows = ROUND / 2;
            let on = |step, row: usize| {
                let (sin, cos) = around(step);
                let (flat, up) = (row as f32 / rows as f32 * std::f32::consts::PI).sin_cos();
                Vec3::new(sin * flat, -up, cos * flat) * 0.5
            };
            let cells = (0..rows).flat_map(|row| (0..ROUND).map(move |at| (at, row)));
            cells
                .map(|(at, row)| {
                    vec![
                        on(at, row),
                        on(at + 1, row),
                        on(at + 1, row + 1),
                        on(at, row + 1),
                    ]
                })
                .collect()
        }
        Shape::Cube | Shape::Bone => {
            // Each side is one axis, and goes round along the two others.
            let side = |axis: usize, way: f32| {
                let corners = [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]];
                corners
                    .map(|[a, b]| {
                        let mut at = Vec3::ZERO;
                        at[axis] = way * 0.5;
                        at[(axis + 1) % 3] = a * way;
                        at[(axis + 2) % 3] = b;
                        at
                    })
                    .to_vec()
            };
            let all = (0..3).flat_map(|axis| [-1.0, 1.0].map(|way| (axis, way)));
            all.map(|(axis, way)| side(axis, way)).collect()
        }
    };
    let turned = |at: &Vec3| model.transform_point3(*at);
    shapes
        .iter()
        .map(|corners| {
            let corners: Vec<Vec3> = corners.iter().map(turned).collect();
            // Newell's way, which a side with two corners in one place doesn't upset.
            let next = corners.iter().cycle().skip(1);
            let out: Vec3 = corners.iter().zip(next).map(|(a, b)| a.cross(*b)).sum();
            (corners, out.normalize_or_zero())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use rndr_motion::{Object, Project};

    use super::*;

    #[test]
    fn a_picture_shows_the_sides_that_face_us_and_fits() {
        for (shape, least, most) in [
            (Shape::Cube, 3, 3),
            (Shape::Plane, 1, 1),
            (Shape::Cylinder, ROUND / 2, ROUND / 2 + 2),
            (Shape::Sphere, 60, 120),
        ] {
            let mut project = Project::default();
            let name = format!("{shape:?}");
            project.add(Object::new(shape, "It", Color::WHITE)).unwrap();
            let picture = Picture::of(project.document());
            let sides = picture.sides.len();
            assert!((least..=most).contains(&sides), "{name} has {sides}");
            let all = || picture.sides.iter().flat_map(|(corners, _)| corners.iter());
            assert!(all().all(|at| at.iter().all(|v| v.abs() < 1.001)));
            let widest = all().fold(0.0_f32, |w, at| w.max(at[0].abs()).max(at[1].abs()));
            assert!((widest - 1.0).abs() < 1e-3, "{name} is {widest}");
        }
        assert!(Picture::of(&Document::default()).sides.is_empty());
    }
}
