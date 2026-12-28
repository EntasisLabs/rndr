//! What a [`Form`](super::Form) is for things that bump into it: pieces without dents.

use std::f32::consts::TAU;

use glam::{Vec2, Vec3};

use super::mesh::{oriented, room, Around, Detail};
use super::{Make, Sketch};

/// How far off the pieces can be, as a share of the size.
const CLOSE: f32 = 0.008;
/// Flat sides around something spun, and pieces of a ring.
const AROUND: usize = 24;
const WEDGES: usize = 16;

/// A piece without a dent, in the space of the shape.
#[derive(Clone, Debug)]
pub(crate) struct Hull {
    pub points: Vec<Vec3>,
    /// Its triangles, against the clock from outside, with the way out.
    sides: Vec<([Vec3; 3], Vec3)>,
    low: Vec3,
    high: Vec3,
}

/// Pieces of `sketch`, squeezed into a box of a unit as the surface was from the one
/// between `low` and `high`.
pub(crate) fn of(sketch: &Sketch, [low, high]: [Vec3; 2]) -> Vec<Hull> {
    let size = high - low;
    let middle = (low + high) * 0.5;
    let detail = Detail::FINE;
    let loops = oriented(sketch);
    let mut lines: Vec<Vec<Vec2>> = loops.iter().map(|l| l.line(detail, 0.0)).collect();
    let spun = sketch.make == Make::Spun;
    if spun && lines[0].iter().all(|at| at.x < super::LEAST) {
        lines.iter_mut().flatten().for_each(|at| at.x = -at.x);
    }
    let close = size.max_element() * CLOSE;
    let pieces = |lines: &[Vec<Vec2>]| {
        let lines: Vec<Vec<Vec2>> = lines.iter().map(|line| simpler(line, close)).collect();
        pieces(&lines, spun)
    };
    let squeezed = |at: Vec3| (at - middle) / size;
    let mut hulls = Vec::new();
    if !spun {
        let lies = sketch.make == Make::Lying;
        for (half, lines) in layers(sketch, &loops, lines) {
            for piece in pieces(&lines) {
                let ring = |z: f32| {
                    let all = piece.iter().map(move |at| match lies {
                        true => Vec3::new(at.x, z, -at.y),
                        false => at.extend(z),
                    });
                    all.map(squeezed).collect()
                };
                hulls.push(Hull::between(&[ring(half), ring(-half)]));
            }
        }
        return hulls;
    }
    let turned = |at: Vec2, share: f32| {
        let (sin, cos) = (share * TAU).sin_cos();
        squeezed(Vec3::new(at.x * sin, at.y, at.x * cos))
    };
    for piece in &pieces(&lines) {
        if is_round(piece) {
            let outer = piece.iter().filter(|at| at.x > 0.0);
            let mut outer: Vec<Vec2> = outer.copied().collect();
            outer.sort_by(|a, b| b.y.total_cmp(&a.y));
            // A tip is a ring of one place.
            let ends = |y: fn(f32, f32) -> f32| piece.iter().map(|at| at.y).reduce(y);
            let (top, low) = (ends(f32::max), ends(f32::min));
            let tip = |y: Option<f32>| y.map(|y| Vec2::new(0.0, y));
            if outer.first().map(|at| at.y) != top {
                outer.splice(0..0, tip(top));
            }
            if outer.last().map(|at| at.y) != low {
                outer.extend(tip(low));
            }
            let rings: Vec<Vec<Vec3>> = outer
                .iter()
                .map(|at| {
                    let all = 0..AROUND;
                    all.map(|step| turned(*at, step as f32 / AROUND as f32))
                        .collect()
                })
                .collect();
            hulls.push(Hull::between(&rings));
        } else {
            for wedge in 0..WEDGES {
                let side = |step: usize| {
                    let share = step as f32 / WEDGES as f32;
                    piece.iter().map(|at| turned(*at, share)).collect()
                };
                // Its outline goes against the clock from the earlier end.
                hulls.push(Hull::between(&[side(wedge), side(wedge + 1)]));
            }
        }
    }
    hulls
}

/// The outline of something thick, and half of how thick it is there. One with soft
/// edges is thinner further out.
fn layers(sketch: &Sketch, loops: &[Around], lines: Vec<Vec<Vec2>>) -> Vec<(f32, Vec<Vec<Vec2>>)> {
    let half = sketch.thick * 0.5;
    let soft = room(loops, sketch.soft * half);
    let mut layers = vec![(half - soft, lines)];
    if soft > half * 0.02 {
        for angle in [45.0_f32, 15.0] {
            let (sin, cos) = angle.to_radians().sin_cos();
            let by = soft * (1.0 - sin);
            let lines = loops.iter().map(|l| l.line(Detail::FINE, by)).collect();
            // The last goes from face to face, as good as.
            let deep = if angle < 20.0 {
                0.0
            } else {
                soft * (1.0 - cos)
            };
            layers.push((half - deep, lines));
        }
    } else {
        layers[0].0 = half;
    }
    // Between the edges of one that is all round there would be nothing.
    layers[0].0 = layers[0].0.max(half * 0.1);
    layers
}

/// Whether a piece is without dents once it is spun: it is on the middle from top to
/// bottom.
fn is_round(piece: &[Vec2]) -> bool {
    let ends = |all: &mut dyn Iterator<Item = f32>| {
        all.fold([f32::INFINITY, f32::NEG_INFINITY], |[low, high], y| {
            [low.min(y), high.max(y)]
        })
    };
    let all = ends(&mut piece.iter().map(|at| at.y));
    all == ends(&mut piece.iter().filter(|at| at.x <= 0.0).map(|at| at.y))
}

/// `line` without points that are within `close` of it anyway.
fn simpler(line: &[Vec2], close: f32) -> Vec<Vec2> {
    // Two that are far apart stay.
    let far = |from: Vec2| {
        let all = line.iter().enumerate();
        let far = all.max_by(|a, b| a.1.distance(from).total_cmp(&b.1.distance(from)));
        far.map_or(0, |(index, _)| index)
    };
    let first = far(line[0]);
    let second = far(line[first]);
    let (first, second) = (first.min(second), first.max(second));
    let mut around = line[first..=second].to_vec();
    let mut kept = keep(&around, close);
    around = line[second..]
        .iter()
        .chain(&line[..=first])
        .copied()
        .collect();
    kept.pop();
    kept.extend(keep(&around, close));
    kept.pop();
    if kept.len() < 3 {
        line.to_vec()
    } else {
        kept
    }
}

/// Douglas and Peucker's way.
fn keep(line: &[Vec2], close: f32) -> Vec<Vec2> {
    let [first, .., last] = line else {
        return line.to_vec();
    };
    let along = (*last - *first).normalize_or_zero();
    let off = |at: &Vec2| {
        if along == Vec2::ZERO {
            at.distance(*first)
        } else {
            along.perp_dot(*at - *first).abs()
        }
    };
    let far = line.iter().enumerate().map(|(index, at)| (index, off(at)));
    let far = far.max_by(|a, b| a.1.total_cmp(&b.1));
    match far {
        Some((index, off)) if off > close => {
            let mut kept = keep(&line[..=index], close);
            kept.pop();
            kept.extend(keep(&line[index..], close));
            kept
        }
        _ => vec![*first, *last],
    }
}

/// A piece that is still growing upwards, from side to side.
struct Growing {
    left: Vec<Vec2>,
    right: Vec<Vec2>,
}

impl Growing {
    /// Against the clock.
    fn done(self) -> Vec<Vec2> {
        let mut all = self.right;
        all.extend(self.left.into_iter().rev());
        all.dedup_by(|a, b| a.distance_squared(*b) < 1e-10);
        if all.len() > 1 && all[0].distance_squared(all[all.len() - 1]) < 1e-10 {
            all.pop();
        }
        all
    }
}

/// Cut what is inside `lines` into pieces without dents. With `spun`, only what is right
/// of the middle.
fn pieces(lines: &[Vec<Vec2>], spun: bool) -> Vec<Vec<Vec2>> {
    let mut heights: Vec<f32> = lines.iter().flatten().map(|at| at.y).collect();
    heights.sort_by(f32::total_cmp);
    let tall = heights.last().copied().unwrap_or(0.0) - heights.first().copied().unwrap_or(0.0);
    heights.dedup_by(|a, b| *a - *b < tall * 1e-4);
    let sides: Vec<[Vec2; 2]> = lines
        .iter()
        .flat_map(|line| line.iter().zip(line.iter().cycle().skip(1)))
        .map(|(a, b)| if a.y < b.y { [*a, *b] } else { [*b, *a] })
        .collect();
    let same = tall * 1e-3 + 1e-6;
    let mut growing: Vec<Growing> = Vec::new();
    let mut done = Vec::new();
    for ends in heights.windows(2) {
        let (low, high) = (ends[0], ends[1]);
        let level = (low + high) * 0.5;
        let at = |[a, b]: &[Vec2; 2], y: f32| {
            a.x + (b.x - a.x) * ((y - a.y) / (b.y - a.y)).clamp(0.0, 1.0)
        };
        let mut crossed: Vec<&[Vec2; 2]> = sides
            .iter()
            .filter(|[a, b]| a.y <= level && b.y > level)
            .collect();
        crossed.sort_by(|a, b| at(a, level).total_cmp(&at(b, level)));
        let mut next = Vec::new();
        for pair in crossed.as_chunks::<2>().0 {
            let mut edge = [low, high].map(|y| [at(pair[0], y), at(pair[1], y)]);
            if spun {
                edge = edge.map(|ends| ends.map(|x| x.max(0.0)));
            }
            let [[l0, r0], [l1, r1]] = edge;
            if (r0 - l0).max(r1 - l1) < 1e-5 {
                continue;
            }
            let slope = |line: &[Vec2]| match line {
                [.., a, b] => (b.x - a.x) / (b.y - a.y),
                _ => 0.0,
            };
            let tilt = |from: f32, to: f32| (to - from) / (high - low);
            // It goes on when that leaves no dent.
            let below = growing.iter().position(|below| {
                let [l, r] = [&below.left, &below.right].map(|line| line[line.len() - 1]);
                (l.x - l0).abs() < same
                    && (r.x - r0).abs() < same
                    && tilt(l0, l1) >= slope(&below.left) - 1e-3
                    && tilt(r0, r1) <= slope(&below.right) + 1e-3
            });
            let mut piece = match below {
                Some(index) => growing.swap_remove(index),
                None => Growing {
                    left: vec![Vec2::new(l0, low)],
                    right: vec![Vec2::new(r0, low)],
                },
            };
            piece.left.push(Vec2::new(l1, high));
            piece.right.push(Vec2::new(r1, high));
            next.push(piece);
        }
        done.extend(std::mem::replace(&mut growing, next));
    }
    done.extend(growing);
    let done = done.into_iter().map(Growing::done);
    done.filter(|piece| piece.len() > 2).collect()
}

impl Hull {
    /// Of `points` and the triangles between them, against the clock from outside.
    pub fn new(points: Vec<Vec3>, corners: &[[u32; 3]]) -> Self {
        let sides = corners.iter().filter_map(|corners| {
            let [a, b, c] = corners.map(|v| points[v as usize]);
            let out = (b - a).cross(c - a);
            (out.length_squared() > 1e-16).then(|| ([a, b, c], out.normalize()))
        });
        Self {
            sides: sides.collect(),
            low: points.iter().copied().fold(Vec3::INFINITY, Vec3::min),
            high: points.iter().copied().fold(Vec3::NEG_INFINITY, Vec3::max),
            points,
        }
    }

    /// Between flat `rings` with as many places each. The first is seen from outside
    /// with its places against the clock, and the last from behind.
    fn between(rings: &[Vec<Vec3>]) -> Self {
        let mut sides = Vec::new();
        let mut add = |a: Vec3, b: Vec3, c: Vec3| {
            let out = (b - a).cross(c - a);
            if out.length_squared() > 1e-16 {
                sides.push(([a, b, c], out.normalize()));
            }
        };
        let (first, last) = (&rings[0], &rings[rings.len() - 1]);
        for index in 1..first.len() - 1 {
            add(first[0], first[index], first[index + 1]);
            add(last[0], last[index + 1], last[index]);
        }
        for pair in rings.windows(2) {
            let count = pair[0].len();
            for index in 0..count {
                let next = (index + 1) % count;
                let [a, b] = [pair[0][index], pair[0][next]];
                let [c, d] = [pair[1][index], pair[1][next]];
                add(a, c, d);
                add(a, d, b);
            }
        }
        let points: Vec<Vec3> = rings.iter().flatten().copied().collect();
        let mut hull = Self {
            low: points.iter().copied().fold(Vec3::INFINITY, Vec3::min),
            high: points.iter().copied().fold(Vec3::NEG_INFINITY, Vec3::max),
            points,
            sides,
        };
        hull.points.sort_by(|a, b| {
            let order = a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y));
            order.then(a.z.total_cmp(&b.z))
        });
        hull.points.dedup();
        hull
    }

    /// The place in it that is nearest to `at`, when it is this large. `None` when that
    /// is further away than `than`.
    pub fn nearest(&self, at: Vec3, size: Vec3, than: f32) -> Option<Vec3> {
        let boxed = at.clamp(self.low * size, self.high * size);
        if boxed.distance_squared(at) > than * than {
            return None;
        }
        let own = at / size;
        let mut is_in = true;
        let mut best: Option<(f32, Vec3)> = None;
        for (corners, out) in &self.sides {
            // Only a side that faces it can be nearest, or one as good as level with it.
            let above = (own - corners[0]).dot(*out);
            if above < -1e-5 {
                continue;
            }
            is_in &= above <= 1e-6;
            let near = on_triangle(corners.map(|c| c * size), at);
            let far = near.distance_squared(at);
            if best.is_none_or(|(best, _)| far < best) {
                best = Some((far, near));
            }
        }
        if is_in {
            return Some(at);
        }
        best.map(|(_, near)| near)
            .filter(|near| near.distance_squared(at) <= than * than)
    }
}

/// The place on a triangle that is nearest to `at`.
fn on_triangle([a, b, c]: [Vec3; 3], at: Vec3) -> Vec3 {
    let out = (b - a).cross(c - a);
    let beside = |from: Vec3, to: Vec3| (to - from).cross(at - from).dot(out) < 0.0;
    let on_side = |from: Vec3, to: Vec3| {
        let along = to - from;
        let share = (at - from).dot(along) / along.length_squared().max(1e-20);
        from + along * share.clamp(0.0, 1.0)
    };
    let sides = [(a, b), (b, c), (c, a)];
    let beyond = sides.into_iter().filter(|(from, to)| beside(*from, *to));
    let near = beyond.map(|(from, to)| on_side(from, to));
    let near = near.min_by(|p, q| p.distance_squared(at).total_cmp(&q.distance_squared(at)));
    near.unwrap_or_else(|| at - out * (at - a).dot(out) / out.length_squared())
}
