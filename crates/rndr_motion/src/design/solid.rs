//! The solids that steps add or take away.

use glam::{DVec2, DVec3, Vec2};
use manifold_rust::linalg::Vec2 as Flat2;
use manifold_rust::manifold::Manifold;
use manifold_rust::polygon::triangulate;
use manifold_rust::types::{Error, MeshGL64};

use super::{Flat, Rib, Side, Spot};
use crate::form::mesh::{oriented, profile, Around, Detail};
use crate::form::Make;

/// Places are whole numbers of these in a unit, so that two sides which are as good as in
/// one place really are.
const FINE: f64 = 1_048_576.0;
/// Steps in each bend of a cross-section, and from each to the next.
const BEND_STEPS: usize = 8;
const RIB_STEPS: usize = 12;
/// The most that light may break between two triangles of a side, and pieces of a side.
const CREASE: f64 = 0.06;
const MOST_PIECES: usize = 12;

/// A side in the numbers that solids carry along.
pub(super) fn number(side: Side) -> u64 {
    // It has to fit 31 bits.
    u64::from(side.mirrored) << 30
        | u64::from(side.step & 0xffff) << 14
        | u64::from(side.part & 0x3fff)
}

pub(super) fn side(number: u64) -> Side {
    Side {
        step: (number >> 14 & 0xffff) as u32,
        part: (number & 0x3fff) as u16,
        mirrored: number >> 30 & 1 == 1,
    }
}

/// Triangles on the way to become a solid.
#[derive(Default)]
pub(super) struct Shell {
    pub places: Vec<DVec3>,
    pub corners: Vec<[u64; 3]>,
    pub sides: Vec<u64>,
}

impl Shell {
    pub fn add(&mut self, corners: [u64; 3], side: u64) {
        let [a, b, c] = corners;
        if a != b && b != c && a != c {
            self.corners.push(corners);
            self.sides.push(side);
        }
    }

    pub fn square(&mut self, [a, b, c, d]: [u64; 4], side: u64) {
        self.add([a, b, c], side);
        self.add([a, c, d], side);
    }

    /// Turned the right way out. `None` when it isn't closed.
    pub fn done(mut self) -> Option<Manifold> {
        for at in &mut self.places {
            *at = (*at * FINE).round() / FINE;
        }
        let volume = |c: &[u64; 3]| {
            let [a, b, c] = c.map(|v| self.places[v as usize]);
            a.dot(b.cross(c))
        };
        if self.corners.iter().map(volume).sum::<f64>() < 0.0 {
            self.corners.iter_mut().for_each(|c| c.swap(1, 2));
        }
        let mesh = MeshGL64 {
            num_prop: 3,
            vert_properties: self.places.iter().flat_map(|at| at.to_array()).collect(),
            tri_verts: self.corners.into_flattened(),
            face_id: self.sides,
            ..MeshGL64::default()
        };
        let solid = Manifold::from_mesh_gl64(&mesh);
        (solid.status() == Error::NoError && !solid.is_empty()).then_some(solid)
    }
}

/// Triangles between `lines`, the first of which goes around it against the clock and the
/// others with it. Their numbers go on from one line to the next.
pub(super) fn fill(lines: &[Vec<DVec2>]) -> Vec<[u64; 3]> {
    let lines: Vec<Vec<Flat2>> = lines
        .iter()
        .map(|line| line.iter().map(|at| Flat2::new(at.x, at.y)).collect())
        .collect();
    let cut = triangulate(&lines, -1.0, true);
    cut.iter()
        .map(|c| [c.x, c.y, c.z].map(|v| v as u64))
        .collect()
}

/// A place in a scene, or a drawing.
fn placed(spot: &Spot, at: Vec2, out: f64) -> DVec3 {
    let [right, up, way] = [spot.right(), spot.up, spot.out].map(|v| v.as_dvec3());
    let at = at.as_dvec2();
    spot.at.as_dvec3() + right * at.x + up * at.y + way * out
}

/// Rings with as many places each, all the way along, and closed at both ends.
pub(super) fn tube(
    rings: &[Vec<Vec<DVec3>>],
    sides: &[Vec<u64>],
    ends: [u64; 2],
    flat: &[Vec<DVec2>],
) -> Shell {
    let mut shell = Shell::default();
    let count: usize = sides.iter().map(Vec::len).sum();
    for ring in rings {
        shell.places.extend(ring.iter().flatten());
    }
    let last = rings.len() - 1;
    for corners in fill(flat) {
        let [a, b, c] = corners;
        shell.add([a, c, b], ends[0]);
        shell.add([a, b, c].map(|v| v + (last * count) as u64), ends[1]);
    }
    for ring in 0..last {
        let mut from = ring * count;
        for own in sides {
            for (at, side) in own.iter().enumerate() {
                let next = (at + 1) % own.len();
                let square = [
                    from + at,
                    from + next,
                    from + next + count,
                    from + at + count,
                ];
                shell.square(square.map(|v| v as u64), *side);
            }
            from += own.len();
        }
    }
    shell
}

/// `drawing` pulled from one end of `range` to the other.
pub(super) fn pulled(step: u32, spot: &Spot, drawing: &Flat, range: [f64; 2]) -> Option<Manifold> {
    let loops = oriented(&drawing.sketch(Make::Standing, 1.0));
    let id = |part| {
        number(Side {
            step,
            part,
            mirrored: false,
        })
    };
    let mut before = 0;
    let mut lines: Vec<Vec<Vec2>> = Vec::new();
    let mut sides: Vec<Vec<u64>> = Vec::new();
    for around in &loops {
        let points = around.points(0.0, Detail::FINE);
        let next = points.iter().cycle().skip(1);
        let own = points.iter().zip(next).map(|(a, b)| {
            let index = before + a.corner;
            id(if a.corner == b.corner && points.len() > 1 {
                Side::bend(index)
            } else {
                Side::along(index)
            })
        });
        sides.push(own.collect());
        lines.push(points.iter().map(|p| p.at).collect());
        before += around.0.len();
    }
    let ring = |out: f64| -> Vec<Vec<DVec3>> {
        let all = lines.iter();
        all.map(|line| line.iter().map(|at| placed(spot, *at, out)).collect())
            .collect()
    };
    let flat: Vec<Vec<DVec2>> = lines
        .iter()
        .map(|line| line.iter().map(|at| at.as_dvec2()).collect())
        .collect();
    let ends = [id(Side::BACK), id(Side::FRONT)];
    tube(&range.map(ring), &sides, ends, &flat).done()
}

/// `drawing` spun about the way up of `spot`.
pub(super) fn spun(step: u32, spot: &Spot, drawing: &Flat) -> Option<Manifold> {
    let steps = Detail::FINE.around;
    let mut shell = Shell::default();
    for chain in profile(&drawing.sketch(Make::Spun, 1.0), Detail::FINE) {
        // Each place that sides meet in once, as a ring, or a point on the middle.
        let mut rings: Vec<(Vec2, u64)> = Vec::new();
        let mut ring = |shell: &mut Shell, at: Vec2| -> (bool, u64) {
            let is_tip = at.x <= 1e-6;
            let known = rings
                .iter()
                .find(|(own, _)| own.distance_squared(at) < 1e-14);
            if let Some((_, from)) = known {
                return (is_tip, *from);
            }
            let from = shell.places.len() as u64;
            for turn in 0..if is_tip { 1 } else { steps } {
                let (sin, cos) = (turn as f64 / steps as f64 * std::f64::consts::TAU).sin_cos();
                let [right, up, out] = [spot.right(), spot.up, spot.out].map(|v| v.as_dvec3());
                let (x, y) = (f64::from(at.x.max(0.0)), f64::from(at.y));
                let place = right * (x * sin) + up * y + out * (x * cos);
                shell.places.push(spot.at.as_dvec3() + place);
            }
            rings.push((at, from));
            (is_tip, from)
        };
        for [a, b] in &chain {
            let part = if a.corner == b.corner {
                Side::bend(a.corner)
            } else {
                Side::along(a.corner)
            };
            let side = number(Side {
                step,
                part,
                mirrored: false,
            });
            let (from, to) = (ring(&mut shell, a.at), ring(&mut shell, b.at));
            let on = |(is_tip, from): (bool, u64), turn: usize| {
                from + if is_tip { 0 } else { (turn % steps) as u64 }
            };
            for turn in 0..steps {
                let square = [
                    on(from, turn),
                    on(from, turn + 1),
                    on(to, turn + 1),
                    on(to, turn),
                ];
                shell.square(square, side);
            }
        }
    }
    shell.done()
}

/// From one of `ribs` to the next, with a little more at each end.
pub(super) fn blended(
    step: u32,
    spot: &Spot,
    ribs: &[Rib],
    smooth: bool,
    more: [f64; 2],
) -> Option<Manifold> {
    let loops: Vec<Around> = ribs
        .iter()
        .map(|rib| Flat::of(rib.outline.clone()).sketch(Make::Standing, 1.0))
        .filter_map(|sketch| oriented(&sketch).into_iter().next())
        .collect();
    let count = loops.first()?.0.len();
    let mut lines: Vec<Vec<Vec2>> = vec![Vec::new(); ribs.len()];
    let mut sides = Vec::new();
    for corner in 0..count {
        let steps = if loops.iter().any(|around| around.is_bent(corner)) {
            BEND_STEPS
        } else {
            0
        };
        for (line, around) in lines.iter_mut().zip(&loops) {
            line.extend(around.bend(corner, steps));
        }
        for at in 0..=steps {
            sides.push(number(Side {
                step,
                part: if at < steps {
                    Side::bend(corner)
                } else {
                    Side::along(corner)
                },
                mirrored: false,
            }));
        }
    }
    let far: Vec<f64> = ribs.iter().map(|rib| rib.at.into()).collect();
    let mut rings: Vec<(f64, Vec<DVec2>)> = Vec::new();
    let slopes: Vec<Vec<DVec2>> = (0..sides.len())
        .map(|on| {
            let own: Vec<DVec2> = lines.iter().map(|line| line[on].as_dvec2()).collect();
            slopes(&far, &own)
        })
        .collect();
    for rib in 0..ribs.len() {
        let line = |rib: usize, on: usize| lines[rib][on].as_dvec2();
        rings.push((far[rib], (0..sides.len()).map(|on| line(rib, on)).collect()));
        if rib + 1 == ribs.len() || !smooth {
            continue;
        }
        let long = far[rib + 1] - far[rib];
        for part in 1..RIB_STEPS {
            let t = part as f64 / RIB_STEPS as f64;
            let (t2, t3) = (t * t, t * t * t);
            let at = |on: usize| {
                line(rib, on) * (2.0 * t3 - 3.0 * t2 + 1.0)
                    + slopes[on][rib] * (long * (t3 - 2.0 * t2 + t))
                    + line(rib + 1, on) * (3.0 * t2 - 2.0 * t3)
                    + slopes[on][rib + 1] * (long * (t3 - t2))
            };
            rings.push((far[rib] + long * t, (0..sides.len()).map(at).collect()));
        }
    }
    divide(&mut rings, &mut sides);
    if let Some(first) = rings.first_mut() {
        first.0 -= more[0];
    }
    if let Some(last) = rings.last_mut() {
        last.0 += more[1];
    }
    let placed = |(out, line): &(f64, Vec<DVec2>)| {
        let all = line.iter().map(|at| placed(spot, at.as_vec2(), *out));
        vec![all.collect::<Vec<_>>()]
    };
    let all: Vec<_> = rings.iter().map(placed).collect();
    let id = |part| {
        number(Side {
            step,
            part,
            mirrored: false,
        })
    };
    let mut shell = tube(&all, &[sides], [id(Side::BACK), id(Side::FRONT)], &[]);
    // The ends are other outlines, so each is filled by itself.
    let count = rings[0].1.len();
    for (at, side, turns) in [
        (0, id(Side::BACK), true),
        (rings.len() - 1, id(Side::FRONT), false),
    ] {
        for [a, b, c] in fill(std::slice::from_ref(&rings[at].1)) {
            let [a, b, c] = [a, b, c].map(|v| v + (at * count) as u64);
            shell.add(if turns { [a, c, b] } else { [a, b, c] }, side);
        }
    }
    shell.done()
}

/// Cut the straight sides of `rings` into pieces where they turn from one ring to the
/// next. Two long triangles can't follow that, and there would be a crease between them.
fn divide(rings: &mut [(f64, Vec<DVec2>)], sides: &mut Vec<u64>) {
    let count = sides.len();
    let pieces: Vec<usize> = (0..count)
        .map(|on| {
            let way = |ring: &(f64, Vec<DVec2>)| ring.1[(on + 1) % count] - ring.1[on];
            let crease = rings.windows(2).map(|two| {
                let [a, b] = [way(&two[0]), way(&two[1])];
                let turn = a.normalize_or_zero().perp_dot(b.normalize_or_zero()).abs();
                turn * a.length().max(b.length()) / (two[1].0 - two[0].0)
            });
            let crease = crease.fold(0.0, f64::max);
            ((crease / CREASE).ceil() as usize).clamp(1, MOST_PIECES)
        })
        .collect();
    let each = |line: &[DVec2]| -> Vec<DVec2> {
        let all = (0..count).flat_map(|on| {
            let (from, to, pieces) = (line[on], line[(on + 1) % count], pieces[on]);
            (0..pieces).map(move |part| from.lerp(to, part as f64 / pieces as f64))
        });
        all.collect()
    };
    for ring in rings {
        ring.1 = each(&ring.1);
    }
    let all = sides.iter().zip(&pieces);
    *sides = all.flat_map(|(side, n)| vec![*side; *n]).collect();
}

/// How steep a line through `values` is at each, so that it never swings out beyond them.
fn slopes(at: &[f64], values: &[DVec2]) -> Vec<DVec2> {
    let count = values.len();
    let step = |i: usize| (values[i + 1] - values[i]) / (at[i + 1] - at[i]);
    let between = |i: usize| {
        let (before, after) = (step(i - 1), step(i));
        let (a, b) = (at[i] - at[i - 1], at[i + 1] - at[i]);
        let one = |p: f64, q: f64| {
            if p * q <= 0.0 {
                0.0
            } else {
                3.0 * (a + b) / ((2.0 * b + a) / p + (b + 2.0 * a) / q)
            }
        };
        DVec2::new(one(before.x, after.x), one(before.y, after.y))
    };
    (0..count)
        .map(|i| match i {
            0 => step(0),
            i if i + 1 == count => step(count - 2),
            i => between(i),
        })
        .collect()
}
