//! The surface of a [`Form`](super::Form), as triangles.

use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, TAU};

use glam::{Vec2, Vec3};

use super::{Corner, Make, Sketch, LEAST};
use crate::scene::Face;

/// A place, a normal, a place on the face's canvas, and whether it is part of a bend.
#[cfg(feature = "viewport")]
pub(crate) const VERTEX_FLOATS: usize = 9;
/// How many triangles have a box around them together.
const BUNCH: usize = 24;

/// How finely bends are cut.
#[derive(Clone, Copy)]
pub(crate) struct Detail {
    /// Steps around something spun.
    pub around: usize,
    /// The most that a bend turns in one step.
    bend: f32,
    /// Steps from a face to a side, when the edge is soft.
    edge: usize,
}

impl Detail {
    pub const FINE: Self = Self {
        around: 64,
        bend: 0.15,
        edge: 5,
    };
    pub const ROUGH: Self = Self {
        around: 18,
        bend: 0.5,
        edge: 1,
    };
}

/// A place on a line, and which way is out on either side of it.
#[derive(Clone, Copy)]
pub(crate) struct Point {
    pub at: Vec2,
    before: Vec2,
    after: Vec2,
    /// The corner it is at, which only modeling asks for.
    #[cfg_attr(not(feature = "design"), expect(dead_code))]
    pub corner: usize,
}

impl Point {
    fn is_bent(self) -> bool {
        self.before == self.after
    }
}

/// Corners with the solid on the left of the line through them.
pub(crate) struct Around(pub Vec<Corner>);

fn area(line: &[Vec2]) -> f32 {
    let next = line.iter().cycle().skip(1);
    line.iter()
        .zip(next)
        .map(|(a, b)| a.perp_dot(*b))
        .sum::<f32>()
        * 0.5
}

/// The outline and the holes of `sketch`, each with the solid on its left.
pub(crate) fn oriented(sketch: &Sketch) -> Vec<Around> {
    let all = sketch.loops().enumerate();
    all.map(|(index, corners)| {
        let mut corners = corners.clone();
        let line: Vec<Vec2> = corners.iter().map(|c| c.at.into()).collect();
        if (area(&line) > 0.0) != (index == 0) {
            corners.reverse();
        }
        Around(corners)
    })
    .collect()
}

impl Around {
    fn at(&self, index: usize) -> Vec2 {
        self.0[index % self.0.len()].at.into()
    }

    /// The way from a corner to the next, and how far that is.
    fn side(&self, index: usize) -> (Vec2, f32) {
        let along = self.at(index + 1) - self.at(index);
        let long = along.length().max(1e-9);
        (along / long, long)
    }

    /// How far from a corner its bend starts, and 0 when it has none.
    fn reach(&self, index: usize) -> f32 {
        let index = index % self.0.len();
        let (a, long) = self.side(index + self.0.len() - 1);
        let (b, next) = self.side(index);
        let reach = self.0[index].round * long.min(next) * 0.5;
        let turns = a.perp_dot(b).atan2(a.dot(b)).abs() > 0.01;
        if turns && reach >= LEAST {
            reach
        } else {
            0.0
        }
    }

    /// Where the lines on both sides of a corner meet once they are moved in by `by`.
    fn moved(&self, index: usize, by: f32) -> Vec2 {
        let (a, _) = self.side(index + self.0.len() - 1);
        let (b, _) = self.side(index);
        let (a, b) = (out(a), out(b));
        self.at(index) - (a + b) / (1.0 + a.dot(b)).max(1e-3) * by
    }

    /// The line `by` inside of it. As many points for any `by`, one for each.
    pub fn points(&self, by: f32, detail: Detail) -> Vec<Point> {
        let count = self.0.len();
        let mut points = Vec::new();
        for index in 0..count {
            let (a, long) = self.side(index + count - 1);
            let (b, _) = self.side(index);
            let turn = a.perp_dot(b).atan2(a.dot(b));
            let (before, after) = (out(a), out(b));
            let reach = self.reach(index);
            if reach == 0.0 {
                points.push(Point {
                    at: self.moved(index, by),
                    before,
                    after,
                    corner: index,
                });
                continue;
            }
            let radius = reach / (turn.abs() * 0.5).tan();
            let side = turn.signum();
            let middle = self.at(index) - a * reach - before * radius * side;
            let steps = (turn.abs() / detail.bend).ceil().max(1.0);
            // Where the bend before ends is where this one starts, when there is nothing
            // straight between them.
            let before_it = self.reach(index + count - 1);
            let first = usize::from(before_it > 0.0 && long - before_it - reach < LEAST);
            for step in first..=steps as usize {
                let way = Vec2::from_angle(turn * step as f32 / steps).rotate(before);
                // Inside of a tight bend there is only a corner.
                let at = if turn > 0.0 && radius < by {
                    self.moved(index, by)
                } else {
                    middle + way * (radius * side - by)
                };
                points.push(Point {
                    at,
                    before: way,
                    after: way,
                    corner: index,
                });
            }
        }
        points
    }

    /// Corner `index` in this many steps, and as many places for one that is sharp.
    #[cfg(feature = "design")]
    pub fn bend(&self, index: usize, steps: usize) -> Vec<Vec2> {
        let (a, _) = self.side(index + self.0.len() - 1);
        let (b, _) = self.side(index);
        let reach = self.reach(index);
        if reach == 0.0 {
            return vec![self.at(index); steps + 1];
        }
        let turn = a.perp_dot(b).atan2(a.dot(b));
        let radius = reach / (turn.abs() * 0.5).tan();
        let out = out(a) * radius * turn.signum();
        let middle = self.at(index) - a * reach - out;
        let way = |step: usize| Vec2::from_angle(turn * step as f32 / steps as f32).rotate(out);
        (0..=steps).map(|step| middle + way(step)).collect()
    }

    /// Whether corner `index` is a bend.
    #[cfg(feature = "design")]
    pub fn is_bent(&self, index: usize) -> bool {
        self.reach(index) > 0.0
    }

    /// The line `by` inside of it.
    pub fn line(&self, detail: Detail, by: f32) -> Vec<Vec2> {
        self.points(by, detail).iter().map(|p| p.at).collect()
    }
}

/// The way out of a solid that is on the left.
fn out(along: Vec2) -> Vec2 {
    Vec2::new(along.y, -along.x)
}

/// Whether two lines of these loops meet, other than where one goes on as the next.
pub(crate) fn crosses(lines: &[Vec<Vec2>]) -> bool {
    struct Side {
        a: Vec2,
        b: Vec2,
        of: usize,
        index: usize,
    }
    let mut sides = Vec::new();
    for (of, line) in lines.iter().enumerate() {
        // Two points in one place are one.
        let mut line = line.clone();
        line.dedup_by(|a, b| a.distance_squared(*b) < 1e-10);
        while line.len() > 1 && line[0].distance_squared(line[line.len() - 1]) < 1e-10 {
            line.pop();
        }
        let count = line.len();
        for index in 0..count {
            let (a, b) = (line[index], line[(index + 1) % count]);
            let next = (line[(index + 2) % count] - b).normalize_or_zero();
            if (b - a).normalize_or_zero().dot(next) < -0.99999 {
                return true;
            }
            let last = index + 1 == count;
            sides.push(Side { a, b, of, index });
            // The last one goes on as the first.
            if last {
                sides[..].last_mut().expect("it was just added").index = usize::MAX;
            }
        }
    }
    sides.sort_by(|a, b| a.a.x.min(a.b.x).total_cmp(&b.a.x.min(b.b.x)));
    for (at, one) in sides.iter().enumerate() {
        let end = one.a.x.max(one.b.x);
        for other in &sides[at + 1..] {
            if other.a.x.min(other.b.x) > end {
                break;
            }
            let joined = one.of == other.of
                && (one.b == other.a || other.b == one.a)
                && (one.index.abs_diff(other.index) == 1
                    || one.index.max(other.index) == usize::MAX);
            if !joined && meet([one.a, one.b], [other.a, other.b]) {
                return true;
            }
        }
    }
    false
}

fn meet([a, b]: [Vec2; 2], [c, d]: [Vec2; 2]) -> bool {
    let side = |from: Vec2, to: Vec2, at: Vec2| (to - from).perp_dot(at - from);
    let (low, high) = (a.min(b).max(c.min(d)), a.max(b).min(c.max(d)));
    low.cmple(high).all()
        && side(a, b, c) * side(a, b, d) <= 0.0
        && side(c, d, a) * side(c, d, b) <= 0.0
}

pub(crate) fn is_in(line: &[Vec2], at: Vec2) -> bool {
    let next = line.iter().cycle().skip(1);
    let crossed = line.iter().zip(next).filter(|(a, b)| {
        (a.y > at.y) != (b.y > at.y) && at.x < (b.x - a.x) * (at.y - a.y) / (b.y - a.y) + a.x
    });
    crossed.count() % 2 == 1
}

/// Whether each hole is inside the first line, and in no other hole. None may cross.
pub(crate) fn nests(lines: &[Vec<Vec2>]) -> bool {
    lines.iter().enumerate().skip(1).all(|(index, hole)| {
        let mut others = lines.iter().enumerate();
        others.all(|(other, line)| other == index || is_in(line, hole[0]) == (other == 0))
    })
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Vertex {
    pub at: Vec3,
    pub normal: Vec3,
    pub uv: Vec2,
    /// Whether it is part of a bend, where the normal goes from one to the next.
    #[cfg_attr(not(feature = "viewport"), expect(dead_code))]
    pub bent: bool,
}

/// What of the surface one canvas is on.
#[derive(Clone, Debug)]
pub(crate) struct Part {
    pub face: Face,
    pub vertices: std::ops::Range<u32>,
    pub ratio: f32,
}

#[derive(Clone, Debug)]
pub(crate) struct Mesh {
    /// Three for each triangle, against the clock from outside.
    pub vertices: Vec<Vertex>,
    pub parts: Vec<Part>,
    /// The boxes around each [`BUNCH`] of triangles.
    boxes: Vec<[Vec3; 2]>,
    /// How soft its edges got, from 0 to 1.
    pub soft: f32,
}

/// The box around each [`BUNCH`] of triangles.
fn boxes(vertices: &[Vertex]) -> Vec<[Vec3; 2]> {
    let bunches = vertices.chunks(BUNCH * 3).map(|bunch| {
        let all = bunch.iter().map(|v| v.at);
        let low = all.clone().fold(Vec3::INFINITY, Vec3::min);
        [low, all.fold(Vec3::NEG_INFINITY, Vec3::max)]
    });
    bunches.collect()
}

/// An edge between two triangles.
#[derive(Clone, Debug)]
pub(crate) struct Edge {
    pub ends: [Vec3; 2],
    normals: [Vec3; 2],
}

impl Edge {
    /// Whether only one of its sides is seen from `eye`.
    pub fn shows(&self, eye: Vec3) -> bool {
        let [a, b] = self.normals.map(|n| n.dot(eye - self.ends[0]) > 0.0);
        a != b
    }
}

impl Mesh {
    /// Of triangles that were cut out of something else, each corner with its normal.
    pub fn cut(corners: Vec<[Vec3; 2]>) -> Self {
        // Light bends over those that aren't just one flat piece.
        let is_bent = |three: &[[Vec3; 2]; 3]| {
            let [a, b, c] = three.map(|[_, normal]| normal);
            a.dot(b).min(a.dot(c)) < 1.0 - 1e-6
        };
        let (triangles, _) = corners.as_chunks::<3>();
        let vertices: Vec<Vertex> = triangles
            .iter()
            .flat_map(|three| {
                let bent = is_bent(three);
                three.map(|[at, normal]| Vertex {
                    at,
                    normal,
                    uv: Vec2::splat(0.5),
                    bent,
                })
            })
            .collect();
        Self {
            parts: vec![Part {
                face: Face::Front,
                vertices: 0..vertices.len() as u32,
                ratio: 1.0,
            }],
            boxes: boxes(&vertices),
            vertices,
            soft: 0.0,
        }
    }

    /// With the corners of the box it was in before it was squeezed into one of a unit.
    /// `None` when there is nothing.
    pub fn new(sketch: &Sketch, detail: Detail) -> Option<(Self, [Vec3; 2])> {
        let mut mesh = Self {
            vertices: Vec::new(),
            parts: Vec::new(),
            boxes: Vec::new(),
            soft: 0.0,
        };
        if sketch.make == Make::Spun {
            mesh.spin(sketch, detail);
        } else {
            mesh.pull(sketch, detail);
        }
        let all = mesh.vertices.iter().map(|v| v.at);
        let low = all.clone().reduce(Vec3::min)?;
        let high = all.reduce(Vec3::max)?;
        let size = (high - low).max(Vec3::splat(1e-6));
        let middle = (low + high) * 0.5;
        for vertex in &mut mesh.vertices {
            vertex.at = (vertex.at - middle) / size;
            vertex.normal = (vertex.normal * size).normalize_or_zero();
        }
        for part in &mesh.parts {
            if part.face == Face::Right || sketch.make == Make::Spun {
                continue;
            }
            let [right, up, _] = part.face.axes();
            for index in part.vertices.clone() {
                let vertex = &mut mesh.vertices[index as usize];
                vertex.uv = Vec2::new(0.5 + vertex.at.dot(right), 0.5 - vertex.at.dot(up));
            }
        }
        mesh.boxes = boxes(&mesh.vertices);
        Some((mesh, [low, high]))
    }

    fn add(&mut self, corners: [Vertex; 3]) {
        let [a, b, c] = corners.map(|v| v.at);
        if (b - a).cross(c - a).length_squared() > 1e-16 {
            self.vertices.extend(corners);
        }
    }

    fn close(&mut self, face: Face, from: usize, ratio: f32) {
        self.parts.push(Part {
            face,
            vertices: from as u32..self.vertices.len() as u32,
            ratio,
        });
    }

    fn pull(&mut self, sketch: &Sketch, detail: Detail) {
        let loops = oriented(sketch);
        let half = sketch.thick * 0.5;
        let soft = room(&loops, sketch.soft * half);
        self.soft = soft / half;
        // From the front face to the back one: how far in, where, and which way is out.
        let mut rings: Vec<(f32, f32, Vec2)> = Vec::new();
        if soft > 0.0 {
            for step in 0..=detail.edge {
                let (sin, cos) = (step as f32 / detail.edge as f32 * FRAC_PI_2).sin_cos();
                let way = Vec2::new(sin, cos);
                rings.push((soft * (1.0 - sin), half - soft * (1.0 - cos), way));
            }
        } else {
            rings.push((0.0, half, Vec2::X));
        }
        let back = rings.iter().rev();
        let back: Vec<_> = back
            .map(|(by, z, way)| (*by, -z, Vec2::new(way.x, -way.y)))
            .collect();
        rings.extend(back);
        // It lies as if it had fallen onto its back.
        let lies = sketch.make == Make::Lying;
        let turn = |at: Vec3| {
            if lies {
                Vec3::new(at.x, at.z, -at.y)
            } else {
                at
            }
        };

        let by = rings[0].0;
        let inner: Vec<Vec<Vec2>> = loops.iter().map(|l| l.line(detail, by)).collect();
        let flat: Vec<[f32; 2]> = inner.iter().flatten().map(|at| at.to_array()).collect();
        let mut holes: Vec<u32> = Vec::new();
        let mut count = 0;
        for line in &inner[..inner.len() - 1] {
            count += line.len() as u32;
            holes.push(count);
        }
        let mut cut: Vec<u32> = Vec::new();
        earcut::Earcut::new().earcut(flat.iter().copied(), &holes, &mut cut);
        let sides = if lies {
            [Face::Top, Face::Bottom]
        } else {
            [Face::Front, Face::Back]
        };
        let all = || flat.iter().map(|at| Vec2::from(*at));
        let wide =
            all().fold(Vec2::NEG_INFINITY, Vec2::max) - all().fold(Vec2::INFINITY, Vec2::min);
        for (face, z) in sides.into_iter().zip([half, -half]) {
            let from = self.vertices.len();
            for corners in cut.as_chunks::<3>().0 {
                let mut at =
                    [corners[0], corners[1], corners[2]].map(|i| Vec2::from(flat[i as usize]));
                if ((at[1] - at[0]).perp_dot(at[2] - at[0]) > 0.0) != (z > 0.0) {
                    at.swap(1, 2);
                }
                self.add(at.map(|at| Vertex {
                    at: turn(at.extend(z)),
                    normal: turn(Vec3::Z * z.signum()),
                    uv: Vec2::ZERO,
                    bent: false,
                }));
            }
            self.close(face, from, wide.x / wide.y.max(1e-6));
        }

        let from = self.vertices.len();
        let lines: Vec<Vec<Point>> = loops.iter().map(|l| l.points(0.0, detail)).collect();
        let long: f32 = lines.iter().map(|line| length(line)).sum();
        let deep: Vec<f32> = rings
            .windows(2)
            .map(|r| Vec2::new(r[0].0, r[0].1).distance(Vec2::new(r[1].0, r[1].1)))
            .collect();
        let depth: f32 = deep.iter().sum();
        let mut u = 0.0;
        for (around, line) in loops.iter().zip(&lines) {
            let rows: Vec<Vec<Point>> = rings.iter().map(|r| around.points(r.0, detail)).collect();
            for index in 0..line.len() {
                let next = (index + 1) % line.len();
                let far = u + line[index].at.distance(line[next].at) / long;
                let mut v = 0.0;
                for (row, deep) in deep.iter().enumerate() {
                    let low = v + deep / depth;
                    let vertex = |row: usize, on: usize, uv: Vec2| {
                        let (_, z, way) = rings[row];
                        let point = rows[row][on];
                        let normal = if on == index {
                            point.after
                        } else {
                            point.before
                        };
                        let bent = soft > 0.0 || point.is_bent();
                        Vertex {
                            at: turn(point.at.extend(z)),
                            normal: turn((normal * way.x).extend(way.y)),
                            uv,
                            bent,
                        }
                    };
                    self.square([
                        vertex(row, index, Vec2::new(u, v)),
                        vertex(row + 1, index, Vec2::new(u, low)),
                        vertex(row + 1, next, Vec2::new(far, low)),
                        vertex(row, next, Vec2::new(far, v)),
                    ]);
                    v = low;
                }
                u = far;
            }
        }
        self.close(Face::Right, from, long / depth);
    }

    fn spin(&mut self, sketch: &Sketch, detail: Detail) {
        let chains = profile(sketch, detail);
        let long: f32 = chains
            .iter()
            .flatten()
            .map(|[a, b]| a.at.distance(b.at))
            .sum();
        let mut wide = 0.0;
        let mut v = 1.0;
        for [a, b] in chains.iter().flatten() {
            let far = a.at.distance(b.at);
            wide += (a.at.x + b.at.x) * 0.5 * far * TAU;
            let next = v - far / long.max(1e-6);
            let bent = a.is_bent() || b.is_bent();
            for step in 0..detail.around {
                let spot = |point: &Point, way: Vec2, step: usize, v: f32| {
                    let u = step as f32 / detail.around as f32;
                    // From the back by way of the left, as on a ball.
                    let (sin, cos) = (u * TAU - TAU * 0.5).sin_cos();
                    let on = |at: Vec2| Vec3::new(at.x * sin, at.y, at.x * cos);
                    Vertex {
                        at: on(point.at),
                        normal: on(way),
                        uv: Vec2::new(u, v),
                        // Flat ends stay flat.
                        bent: bent || way.x.abs() > 1e-4,
                    }
                };
                self.square([
                    spot(a, a.after, step, v),
                    spot(a, a.after, step + 1, v),
                    spot(b, b.before, step + 1, next),
                    spot(b, b.before, step, next),
                ]);
            }
            v = next;
        }
        self.close(Face::Front, 0, wide / long.max(1e-6) / long.max(1e-6));
    }

    fn square(&mut self, [a, b, c, d]: [Vertex; 4]) {
        self.add([a, b, c]);
        self.add([a, c, d]);
    }

    pub fn triangles(&self) -> impl Iterator<Item = [Vec3; 3]> + '_ {
        let corners = self.vertices.as_chunks::<3>().0.iter();
        corners.map(|c| [c[0].at, c[1].at, c[2].at])
    }

    pub fn hit(&self, start: Vec3, step: Vec3) -> Option<(Face, [f32; 2], f32)> {
        let mut nearest: Option<(usize, [f32; 3], f32)> = None;
        // One that stays level never gets to a side, but it can start on it.
        let over = step
            .to_array()
            .map(|v| if v.abs() < 1e-12 { 1e12 } else { v.recip() });
        let over = Vec3::from_array(over);
        for (bunch, [low, high]) in self.boxes.iter().enumerate() {
            let (a, b) = ((*low - start) * over, (*high - start) * over);
            let near = a.min(b).max_element();
            let far = a.max(b).min_element();
            let best = nearest.map_or(f32::INFINITY, |(.., far)| far);
            // A flat one has a box without thickness.
            if near > far + near.abs() * 1e-5 + 1e-6 || far < 0.0 || near > best {
                continue;
            }
            let from = bunch * BUNCH * 3;
            let to = (from + BUNCH * 3).min(self.vertices.len());
            for at in (from..to).step_by(3) {
                let [a, b, c] = [0, 1, 2].map(|i| self.vertices[at + i].at);
                if let Some((shares, far)) = triangle_hit([a, b, c], start, step) {
                    if nearest.is_none_or(|(.., best)| far < best) {
                        nearest = Some((at, shares, far));
                    }
                }
            }
        }
        let (at, shares, far) = nearest?;
        let part = self
            .parts
            .iter()
            .find(|p| p.vertices.contains(&(at as u32)))?;
        let uv: Vec2 = (0..3).map(|i| self.vertices[at + i].uv * shares[i]).sum();
        Some((part.face, uv.to_array(), far))
    }

    /// Every edge where the surface turns.
    pub fn edges(&self) -> Vec<Edge> {
        // Places that are as good as the same are.
        let key = |at: Vec3| (at * 16384.0).round().as_ivec3();
        let mut open: HashMap<[glam::IVec3; 2], (Vec3, Vec3)> = HashMap::new();
        let mut edges = Vec::new();
        for corners in self.triangles() {
            let [a, b, c] = corners;
            let normal = (b - a).cross(c - a).normalize_or_zero();
            for (from, to) in [(a, b), (b, c), (c, a)] {
                let ends = [key(from), key(to)];
                if let Some((other, _)) = open.remove(&[ends[1], ends[0]]) {
                    if normal.dot(other) < 0.99999 {
                        edges.push(Edge {
                            ends: [from, to],
                            normals: [normal, other],
                        });
                    }
                } else {
                    open.insert(ends, (normal, from));
                }
            }
        }
        edges
    }

    /// The faces that it has vertices for, whether or not they can be drawn on.
    #[cfg(feature = "viewport")]
    pub fn faces(&self) -> impl Iterator<Item = Face> + '_ {
        self.parts.iter().map(|part| part.face)
    }

    /// Those of its vertices that are on `face`.
    #[cfg(feature = "viewport")]
    pub fn vertices_of(&self, face: Face) -> Option<std::ops::Range<u32>> {
        let part = self.parts.iter().find(|part| part.face == face)?;
        Some(part.vertices.clone())
    }

    /// What `MadeIn` in viewport.wgsl reads.
    #[cfg(feature = "viewport")]
    pub fn floats(&self) -> Vec<f32> {
        let all = self.vertices.iter().flat_map(|v| {
            let [x, y, z] = v.at.to_array();
            let n = v.normal;
            [
                x,
                y,
                z,
                n.x,
                n.y,
                n.z,
                v.uv.x,
                v.uv.y,
                f32::from(u8::from(v.bent)),
            ]
        });
        all.collect()
    }
}

fn length(line: &[Point]) -> f32 {
    let next = line.iter().cycle().skip(1);
    line.iter()
        .zip(next)
        .map(|(a, b)| a.at.distance(b.at))
        .sum()
}

/// How far the lines can go in, up to `wanted`, before they run into each other.
pub(super) fn room(loops: &[Around], wanted: f32) -> f32 {
    let moved = |around: &Around, by| around.line(Detail::ROUGH, by);
    let still: Vec<Vec<Vec2>> = loops.iter().map(|l| moved(l, 0.0)).collect();
    let mut by = wanted;
    for _ in 0..16 {
        if by < LEAST {
            return 0.0;
        }
        let lines: Vec<Vec<Vec2>> = loops.iter().map(|l| moved(l, by)).collect();
        // No line of it may have turned around.
        let keeps_going = still.iter().zip(&lines).all(|(was, now)| {
            let next = |index| (index + 1) % was.len();
            let mut all = 0..was.len();
            all.all(|i| (now[next(i)] - now[i]).dot(was[next(i)] - was[i]) >= -1e-9)
        });
        // One far enough in is past the others, and crosses nothing.
        if keeps_going && !crosses(&lines) && nests(&lines) {
            return by;
        }
        by *= 0.75;
    }
    0.0
}

/// The lines to spin, each with what comes after it, from the bottom up on the
/// outside. What is left of the middle is cut off, unless there is nothing else.
pub(crate) fn profile(sketch: &Sketch, detail: Detail) -> Vec<Vec<[Point; 2]>> {
    let mut loops: Vec<Vec<Point>> = oriented(sketch)
        .iter()
        .map(|l| l.points(0.0, detail))
        .collect();
    if loops[0].iter().all(|p| p.at.x < LEAST) {
        let flip = |v: Vec2| Vec2::new(-v.x, v.y);
        for line in &mut loops {
            line.reverse();
            for p in line.iter_mut() {
                (p.at, p.before, p.after) = (flip(p.at), flip(p.after), flip(p.before));
            }
        }
    }
    let mut chains = Vec::new();
    for line in &loops {
        let mut sides = Vec::new();
        for (index, a) in line.iter().enumerate() {
            let b = line[(index + 1) % line.len()];
            // Where it goes over the middle.
            let cut = |inside: Point, other: Point| {
                let share = inside.at.x / (inside.at.x - other.at.x);
                Point {
                    at: inside.at.lerp(other.at, share).with_x(0.0),
                    ..other
                }
            };
            let side = match (a.at.x > 0.0, b.at.x > 0.0) {
                (true, true) => [*a, b],
                (true, false) => [*a, cut(*a, b)],
                (false, true) => [cut(b, *a), b],
                // Along the middle there is nothing to spin.
                (false, false) => {
                    sides.push(None);
                    continue;
                }
            };
            sides.push(Some(side));
        }
        let first = sides.iter().position(Option::is_none).unwrap_or(0);
        sides.rotate_left(first);
        chains.push(sides.into_iter().flatten().collect());
    }
    chains
}

/// The shares of the corners where a ray comes in through a triangle, and how far that
/// is.
pub(super) fn triangle_hit(
    [a, b, c]: [Vec3; 3],
    start: Vec3,
    step: Vec3,
) -> Option<([f32; 3], f32)> {
    let (ab, ac) = (b - a, c - a);
    let across = step.cross(ac);
    let facing = ab.dot(across);
    // From behind it is on the way out.
    if facing <= 0.0 {
        return None;
    }
    let from = start - a;
    let u = from.dot(across) / facing;
    let up = from.cross(ab);
    let v = step.dot(up) / facing;
    let far = ac.dot(up) / facing;
    // A little over the edge, or a ray could slip through between two.
    let inside = u >= -1e-5 && v >= -1e-5 && u + v <= 1.0 + 1e-5;
    (inside && far > 0.0).then_some(([1.0 - u - v, u, v], far))
}
