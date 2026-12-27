//! A figure to pose, made of ordinary shapes.

use rndr_core::Color;
use rndr_motion::glam::Vec3;
use rndr_motion::{Object, Shape, Track};

type Parts = Vec<(Object, Option<usize>)>;

const HIPS: usize = 0;
const CHEST: usize = 1;

/// The colours it is made in.
pub struct Colors {
    pub top: Color,
    pub legs: Color,
    pub skin: Color,
}

/// A figure called `name`, two units high, that stands at `x` and faces +Z.
/// The first part is its hips, and everything else follows them.
pub fn parts(name: String, x: f32, colors: &Colors) -> Parts {
    let Colors { top, legs, skin } = *colors;
    let hips = part(
        Shape::Cube,
        &name,
        legs,
        [x, 0.978, 0.0],
        [0.42, 0.2, 0.26],
        [0.0; 3],
    );
    let chest = part(
        Shape::Cube,
        "Chest",
        top,
        [0.0, 0.08, 0.0],
        [0.5, 0.56, 0.28],
        [0.0, -0.5, 0.0],
    );
    let head = part(
        Shape::Sphere,
        "Head",
        skin,
        [0.0, 0.57, 0.0],
        [0.36, 0.4, 0.36],
        [0.0, -0.5, 0.0],
    );
    let mut parts = vec![(hips, None), (chest, Some(HIPS)), (head, Some(CHEST))];
    // It faces us, so its left is on our right.
    for (side, way) in [("Left", 1.0), ("Right", -1.0)] {
        let name = |part: &str| format!("{side} {part}");
        let mut limb = |of: usize, part: &str, color, at: [f32; 3], width: f32, length: f32| {
            let limb = limb(&name(part), color, at, width, length);
            parts.push((limb, Some(of)));
            parts.len() - 1
        };
        let shoulder = [way * 0.33, 0.48, 0.0];
        let upper = limb(CHEST, "upper arm", top, shoulder, 0.14, 0.34);
        let lower = limb(upper, "forearm", top, [0.0, -0.34, 0.0], 0.12, 0.3);
        let thigh = limb(HIPS, "thigh", legs, [way * 0.12, -0.05, 0.0], 0.18, 0.42);
        let shin = limb(thigh, "shin", legs, [0.0, -0.42, 0.0], 0.15, 0.42);
        let hand = part(
            Shape::Sphere,
            &name("hand"),
            skin,
            [0.0, -0.33, 0.0],
            [0.15, 0.18, 0.15],
            [0.0, 0.4, 0.0],
        );
        let foot = part(
            Shape::Cube,
            &name("foot"),
            skin,
            [0.0, -0.42, 0.0],
            [0.17, 0.1, 0.32],
            [0.0, 0.4, -0.2],
        );
        parts.extend([(hand, Some(lower)), (foot.to_plant(), Some(shin))]);
        // A slight bend says which way elbows and knees go.
        let bends = [(upper, 4.0), (lower, -8.0), (thigh, -4.0), (shin, 8.0)];
        for (part, degrees) in bends {
            parts[part].0.rotation = Track::new(Vec3::X * degrees);
        }
        for (part, degrees) in [(shin + 1, 4.0), (shin + 2, -4.0)] {
            parts[part].0.rotation = Track::new(Vec3::X * degrees);
        }
    }
    parts
}

fn part(
    shape: Shape,
    name: &str,
    color: Color,
    at: [f32; 3],
    size: [f32; 3],
    joint: [f32; 3],
) -> Object {
    let mut object = Object::new(shape, name, color).at(at.into());
    object.joint = joint.into();
    object.scale = Track::new(size.into());
    object
}

/// A limb that hangs from `at`, with `length` from its joint to the next one.
/// It goes on past both, so that a bend has no gap.
fn limb(name: &str, color: Color, at: [f32; 3], width: f32, length: f32) -> Object {
    let whole = length + width;
    let joint = [0.0, length / whole / 2.0, 0.0];
    let size = [width, whole, width];
    part(Shape::Cylinder, name, color, at, size, joint)
}

#[cfg(test)]
mod tests {
    use rndr_motion::{Document, Project};

    use super::*;

    #[test]
    fn a_figure_stands_on_the_floor() {
        let colors = Colors {
            top: Color::WHITE,
            legs: Color::WHITE,
            skin: Color::WHITE,
        };
        let mut project = Project::new(Document::default());
        project
            .add_group(parts("Figure".into(), 2.0, &colors))
            .unwrap();
        let document = project.document();
        assert_eq!(document.objects().len(), 15);
        let span = |name: &str| {
            let object = document.objects().iter().find(|o| o.name == name);
            let cube = document.placed(object.unwrap().id(), 0.0).unwrap().cube;
            let half = cube.scale.y / 2.0;
            [cube.position.y - half, cube.position.y + half]
        };
        for foot in ["Left foot", "Right foot"] {
            assert!(span(foot)[0].abs() < 1e-3, "{:?}", span(foot));
        }
        assert!((1.9..2.1).contains(&span("Head")[1]));
        for object in document.objects() {
            let [low, _] = span(&object.name);
            assert!(low > -0.01, "{}", object.name);
        }
    }
}
