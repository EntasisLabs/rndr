//! What films are made with: chance, easing, and shapes in their places.

use std::sync::Arc;

use rndr_core::Color;
use rndr_motion::glam::{Quat, Vec3};
use rndr_motion::{Corner, Cube, Form, Look, Make, OrbitCamera, Shape, Sketch};

/// A number from 0 to 1 that is always the same for `seed`.
pub fn chance(seed: u32) -> f32 {
    let mut bits = seed.wrapping_mul(0x9e37_79b9) ^ 0x5bd1_e995;
    bits = (bits ^ (bits >> 15)).wrapping_mul(0x85eb_ca6b);
    bits = (bits ^ (bits >> 13)).wrapping_mul(0xc2b2_ae35);
    (bits ^ (bits >> 16)) as f32 / u32::MAX as f32
}

/// A number from `low` to `high` that is always the same for `seed`.
pub fn between(seed: u32, low: f32, high: f32) -> f32 {
    mix(low, high, chance(seed))
}

/// From `a` to `b`.
pub fn mix(a: f32, b: f32, along: f32) -> f32 {
    a + (b - a) * along
}

/// From 0 to 1 as `x` goes from `from` to `to`, slow at both ends.
pub fn smooth(from: f32, to: f32, x: f32) -> f32 {
    let along = ((x - from) / (to - from)).clamp(0.0, 1.0);
    along * along * (3.0 - 2.0 * along)
}

/// Like [`smooth`], with a quick start and a long, soft landing.
pub fn land(from: f32, to: f32, x: f32) -> f32 {
    let left = 1.0 - ((x - from) / (to - from)).clamp(0.0, 1.0);
    1.0 - left * left * left * left
}

/// 1 between `from` and `to`, and 0 outside. It takes `edge` seconds to come and go.
pub fn during(from: f32, to: f32, edge: f32, x: f32) -> f32 {
    smooth(from, from + edge, x) * (1.0 - smooth(to - edge, to, x))
}

/// Smooth noise from −1 to 1.
pub fn wave([x, y]: [f32; 2], seed: i32) -> f32 {
    let (cx, cy) = (x.floor(), y.floor());
    let ease = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let (tx, ty) = (x - cx, y - cy);
    let slope = |dx: i32, dy: i32| {
        let seed = (cx as i32 + dx) * 7919 + (cy as i32 + dy) * 104_729 + seed * 1_299_709;
        let (sin, cos) = (chance(seed as u32) * std::f32::consts::TAU).sin_cos();
        cos * (tx - dx as f32) + sin * (ty - dy as f32)
    };
    let low = mix(slope(0, 0), slope(1, 0), ease(tx));
    let high = mix(slope(0, 1), slope(1, 1), ease(tx));
    mix(low, high, ease(ty)) * 1.5
}

/// From one colour to another.
pub fn blend(a: Color, b: Color, along: f32) -> Color {
    let along = along.clamp(0.0, 1.0);
    let mut both = a;
    both.r = mix(a.r, b.r, along);
    both.g = mix(a.g, b.g, along);
    both.b = mix(a.b, b.b, along);
    both.a = mix(a.a, b.a, along);
    both
}

/// A camera at `eye` that looks at `target`, with a view `degrees` high.
pub fn camera(eye: Vec3, target: Vec3, degrees: f32) -> OrbitCamera {
    let back = eye - target;
    OrbitCamera {
        target,
        yaw: back.x.atan2(back.z),
        pitch: back.y.atan2(back.x.hypot(back.z)),
        distance: back.length(),
        fov_y: degrees.to_radians(),
        fit: 0.0,
        ortho_height: None,
    }
}

/// A smooth way through places at given times.
pub fn way(stops: &[(f32, Vec3)], at: f32) -> Vec3 {
    let next = stops.partition_point(|(time, _)| *time <= at);
    if next == 0 {
        return stops[0].1;
    }
    let last = stops.len() - 1;
    if next > last {
        return stops[last].1;
    }
    let (from, a) = stops[next - 1];
    let (to, b) = stops[next];
    // How fast it goes at a stop. It rests at both ends.
    let speed = |stop: usize| {
        if stop == 0 || stop == last {
            return Vec3::ZERO;
        }
        let (before, a) = stops[stop - 1];
        let (after, b) = stops[stop + 1];
        (b - a) / (after - before)
    };
    let long = to - from;
    let t = (at - from) / long;
    let (t2, t3) = (t * t, t * t * t);
    a * (2.0 * t3 - 3.0 * t2 + 1.0)
        + speed(next - 1) * long * (t3 - 2.0 * t2 + t)
        + b * (3.0 * t2 - 2.0 * t3)
        + speed(next) * long * (t3 - t2)
}

/// How polished something is, from metal to stone.
pub fn metal(roughness: f32) -> Look {
    Look {
        metallic: 1.0,
        roughness: Some(roughness),
        ..Look::default()
    }
}

/// Something that isn't metal.
pub fn matte(roughness: f32) -> Look {
    Look {
        roughness: Some(roughness),
        ..Look::default()
    }
}

/// Something that gives light.
pub fn lit(glow: f32) -> Look {
    Look { glow, ..matte(0.6) }
}

/// One of the shapes that come with a scene, in its place.
pub fn solid(shape: Shape, position: Vec3, scale: Vec3, color: Color, look: Look) -> Cube {
    Cube {
        shape,
        position,
        scale,
        color,
        look,
        ..Cube::default()
    }
}

/// A round bar between two places.
pub fn rod(from: Vec3, to: Vec3, thick: f32, color: Color, look: Look) -> Cube {
    let along = to - from;
    Cube {
        rotation: Quat::from_rotation_arc(Vec3::Y, along.normalize_or(Vec3::Y)),
        ..solid(
            Shape::Cylinder,
            (from + to) * 0.5,
            Vec3::new(thick, along.length(), thick),
            color,
            look,
        )
    }
}

/// A shape that a film draws and cuts itself, used as often as it likes.
#[derive(Clone)]
pub struct Piece(Arc<Form>);

impl Piece {
    /// Cut `outline` out of a sheet, `thick`, with edges as round as `soft`.
    pub fn cut(
        outline: Vec<Corner>,
        holes: Vec<Vec<Corner>>,
        make: Make,
        thick: f32,
        soft: f32,
    ) -> Self {
        let sketch = Sketch {
            outline,
            holes,
            make,
            thick,
            soft,
        };
        Self(Arc::new(
            Form::new(sketch).expect("a film's own outlines are sound"),
        ))
    }

    /// Spin an outline about its middle.
    pub fn spun(outline: Vec<Corner>) -> Self {
        Self::cut(outline, Vec::new(), Make::Spun, 1.0, 0.0)
    }

    /// Put it where the middle of its drawing is at `at`.
    pub fn at(&self, at: Vec3, rotation: Quat, times: f32, color: Color, look: Look) -> Cube {
        Cube {
            rotation,
            ..solid(
                Shape::Made(Arc::clone(&self.0)),
                at + rotation * (self.0.middle() * times),
                self.0.size() * times,
                color,
                look,
            )
        }
    }
}

/// The corners of a circle. More `sides` bring it closer to one.
pub fn ring(middle: [f32; 2], reach: f32, sides: usize) -> Vec<Corner> {
    let turn = std::f32::consts::TAU / sides as f32;
    let corner = |side: usize| {
        let (sin, cos) = (side as f32 * turn).sin_cos();
        // Corners that bend all the way touch the circle halfway between two.
        let out = reach / (turn * 0.5).cos();
        Corner::round([middle[0] + cos * out, middle[1] + sin * out])
    };
    (0..sides).map(corner).collect()
}

/// The corners of a box with corners cut round.
pub fn block(middle: [f32; 2], size: [f32; 2], round: f32) -> Vec<Corner> {
    let [x, y] = size.map(|side| side * 0.5);
    [[-x, -y], [x, -y], [x, y], [-x, y]]
        .map(|[dx, dy]| Corner {
            at: [middle[0] + dx, middle[1] + dy],
            round,
        })
        .to_vec()
}
