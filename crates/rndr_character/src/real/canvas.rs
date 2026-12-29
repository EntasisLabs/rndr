//! Pictures that are painted here.

use glam::{Vec2, Vec3, Vec4};

use crate::material::{from_linear, Picture};
use crate::people::{People, Quad};

/// Colours in linear light, row by row from the top.
pub(crate) struct Canvas {
    pub wide: usize,
    pub high: usize,
    pub dots: Vec<Vec4>,
}

impl Canvas {
    pub fn new(wide: usize, high: usize, color: Vec4) -> Self {
        Self {
            wide,
            high,
            dots: vec![color; wide * high],
        }
    }

    /// One of colours. `is_color` is false for numbers that aren't.
    pub fn picture(&self, is_color: bool, has_holes: bool) -> Picture {
        let count = if has_holes { 4 } else { 3 };
        let mut bytes = Vec::with_capacity(self.dots.len() * count);
        for dot in &self.dots {
            let byte = |n: f32| (n.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            let shown = |n: f32| if is_color { from_linear(n) } else { n };
            bytes.extend([dot.x, dot.y, dot.z].map(|n| byte(shown(n))));
            bytes.extend(has_holes.then(|| byte(dot.w)));
        }
        let kind = if has_holes {
            png::ColorType::Rgba
        } else {
            png::ColorType::Rgb
        };
        let mut file = Vec::new();
        let mut to = png::Encoder::new(&mut file, self.wide as u32, self.high as u32);
        to.set_color(kind);
        to.set_depth(png::BitDepth::Eight);
        to.set_compression(png::Compression::Fast);
        to.set_filter(png::Filter::Sub);
        let written = to
            .write_header()
            .and_then(|mut to| to.write_image_data(&bytes));
        debug_assert!(written.is_ok(), "there is room in memory");
        Picture::new(file).unwrap_or_else(|_| unreachable!("it was written as a PNG"))
    }
}

/// Go over all dots of a picture that quads of the data are on, with where each is on the
/// data and what `own` says for its points. Those just beside a quad count too, so that no
/// edge shows.
pub(crate) fn each_dot(
    people: &People,
    quads: &[Quad],
    size: usize,
    own: impl Fn(u32) -> f32,
    mut dot: impl FnMut(usize, Vec3, f32),
) {
    let mut near = vec![f32::INFINITY; size * size];
    let mut places = vec![Vec4::ZERO; size * size];
    for quad in quads {
        for corners in [[0, 1, 2], [0, 2, 3]] {
            let at = corners.map(|c| {
                let point = quad[c][0];
                people.points[point as usize].extend(own(point))
            });
            let on = corners.map(|c| people.uvs[quad[c][1] as usize] * size as f32);
            triangle(at, on, size, &mut near, &mut places);
        }
    }
    for (at, place) in places.into_iter().enumerate() {
        if near[at].is_finite() {
            dot(at, place.truncate(), place.w);
        }
    }
}

fn triangle(at: [Vec4; 3], on: [Vec2; 3], size: usize, near: &mut [f32], places: &mut [Vec4]) {
    /// How many dots beside it.
    const BESIDE: f32 = 3.0;
    let [a, b, c] = on;
    let area = (b - a).perp_dot(c - a);
    if area.abs() < 1e-9 {
        return;
    }
    let low = (a.min(b).min(c) - BESIDE).max(Vec2::ZERO);
    let high = (a.max(b).max(c) + BESIDE).min(Vec2::splat(size as f32 - 1.0));
    for y in low.y as usize..=high.y as usize {
        for x in low.x as usize..=high.x as usize {
            let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
            let shares = Vec3::new((b - p).perp_dot(c - p), (c - p).perp_dot(a - p), 0.0) / area;
            let shares = shares.with_z(1.0 - shares.x - shares.y);
            // The nearest place that is inside.
            let inside = shares.max(Vec3::ZERO);
            let inside = inside / inside.element_sum();
            let spot = a * inside.x + b * inside.y + c * inside.z;
            let far = spot.distance_squared(p);
            let index = y * size + x;
            if far <= BESIDE * BESIDE && far < near[index] {
                near[index] = far;
                places[index] = at[0] * inside.x + at[1] * inside.y + at[2] * inside.z;
            }
        }
    }
}
