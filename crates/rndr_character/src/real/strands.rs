//! Hair as strands. A tuft of them is a picture on a narrow strip.

use std::collections::BTreeMap;

use glam::{Vec2, Vec3, Vec4};

use super::canvas::Canvas;
use super::{noise, Chance};
use crate::material::{Picture, Stuff};
use crate::mesh::{Corner, Mesh, PointId, Weights};
use crate::people::People;
use crate::Material;

/// How full a tuft is. Each is a column of the picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tuft {
    /// Nothing shows between its strands, and it is darker, as it is under others.
    Under,
    Full,
    Loose,
    /// Only a few strands.
    Stray,
}

const COLUMNS: usize = 4;
/// Dots of the picture across a tuft, and along it.
const ACROSS: usize = 128;
const ALONG: usize = 512;

/// Strands of hair, one on each side of the other, from the root at the top to the tips.
pub(crate) fn picture() -> Picture {
    let wide = COLUMNS * ACROSS;
    let mut canvas = Canvas::new(wide, ALONG, Vec4::new(0.62, 0.62, 0.62, 0.0));
    let kinds = [
        (120, 0.50, 0.55),
        (92, 0.92, 0.42),
        (46, 1.0, 0.30),
        (9, 1.0, 0.45),
    ];
    for (column, (count, light, even)) in kinds.into_iter().enumerate() {
        let mut chance = Chance::new(column as u32 + 17);
        for n in 0..count {
            strand(&mut canvas, column, &mut chance, light, even, n);
        }
    }
    canvas.picture(true, true)
}

fn strand(
    canvas: &mut Canvas,
    column: usize,
    chance: &mut Chance,
    light: f32,
    even: f32,
    n: usize,
) {
    let wide = ACROSS as f32;
    let from = chance.within(0.06, 0.94);
    // They come together to a few points at the tips.
    let point = ((from * 5.0).floor() + 0.5) / 5.0 + chance.within(-0.06, 0.06);
    let ends = chance.within(even, 1.0).sqrt();
    let starts = chance.next().powi(2) * 0.11;
    let tone = light * chance.within(0.62, 1.0) * if n.is_multiple_of(7) { 1.12 } else { 1.0 };
    let waves = (
        chance.within(2.0, 7.0),
        chance.within(0.0, 6.0),
        chance.within(0.002, 0.014),
    );
    let thick = chance.within(0.8, 1.45);
    for y in 0..ALONG {
        let along = (y as f32 + 0.5) / ALONG as f32;
        if along < starts || along > ends {
            continue;
        }
        let to = from + (point - from) * 0.75 * along.powf(2.2);
        let x = to + waves.2 * (along * waves.0 + waves.1).sin();
        let middle = x.clamp(0.02, 0.98) * wide;
        let end = ((ends - along) / 0.16).clamp(0.0, 1.0);
        let half = thick * (0.35 + 0.65 * end);
        let low = (middle - half - 1.0).floor().max(0.0) as usize;
        for x in low..((middle + half + 2.0) as usize).min(ACROSS) {
            let off = (x as f32 + 0.5 - middle).abs();
            let covers = (half + 0.5 - off).clamp(0.0, 1.0) * end.sqrt();
            // Round, so its middle is the lightest.
            let round = 0.80 + 0.20 * (1.0 - (off / (half + 0.5)).min(1.0).powi(2)).sqrt();
            // Less light gets to the roots.
            let deep = 0.50 + 0.50 * (along / 0.22).min(1.0);
            // What is dark is warmer than what is light.
            let tone = (tone * round * deep).min(1.0);
            let tone = Vec3::new(tone.powf(0.8), tone.powf(1.2), tone.powf(1.08));
            let dot = &mut canvas.dots[y * COLUMNS * ACROSS + column * ACROSS + x];
            let color = dot.truncate().lerp(tone, covers);
            *dot = color.extend(dot.w + (1.0 - dot.w) * covers);
        }
    }
}

/// What strands of that colour are made of.
pub(crate) fn material(name: &str, finish: crate::Finish) -> Material {
    Material {
        stuff: Stuff::Hair,
        two_sided: true,
        holes: Some(0.45),
        ..finish.material(name)
    }
}

/// A strip of hair on the body of the data.
pub(crate) struct Strip {
    /// Where its middle goes, from the root to the tip, and the way away from the head.
    pub line: Vec<(Vec3, Vec3)>,
    /// How wide it is where it is the widest.
    pub wide: f32,
    pub tuft: Tuft,
}

/// A place of a strip on someone, with what moves it.
pub(crate) struct Put {
    pub at: Vec3,
    pub out: Vec3,
    pub weights: Weights,
}

/// Add a strip that is at these places now.
pub(crate) fn add(mesh: &mut Mesh, strip: &Strip, line: &[Put]) {
    let count = line.len();
    if count < 2 {
        return;
    }
    let column = match strip.tuft {
        Tuft::Under => 0.0,
        Tuft::Full => 1.0,
        Tuft::Loose => 2.0,
        Tuft::Stray => 3.0,
    };
    let mut rows: Vec<[Corner; 3]> = Vec::with_capacity(count);
    for (n, put) in line.iter().enumerate() {
        let way = line[(n + 1).min(count - 1)].at - line[n.saturating_sub(1)].at;
        let across = way.cross(put.out).normalize_or(Vec3::X);
        let out = across.cross(way).normalize_or(put.out);
        let along = n as f32 / (count - 1) as f32;
        // Narrow where it grows out and at the tip.
        let half = strip.wide
            * 0.5
            * (0.72 + 0.28 * (along * 5.0).min(1.0))
            * (1.0 - 0.35 * along * along);
        let row = [-1.0_f32, 0.0, 1.0].map(|side| {
            // Bent around the head a bit.
            let at = put.at + across * side * half - out * side.abs() * half * 0.22;
            let u = (column + 0.5 + side * 0.48) / COLUMNS as f32;
            Corner {
                normal: Some((out + across * side * 0.45).normalize_or(out)),
                ..Corner::new(
                    mesh.add_point(at, put.weights),
                    Vec2::new(u, 0.004 + along * 0.992),
                )
            }
        });
        rows.push(row);
    }
    for rows in rows.windows(2) {
        for side in 0..2 {
            let corners = [
                rows[0][side],
                rows[1][side],
                rows[1][side + 1],
                rows[0][side + 1],
            ];
            mesh.add_face(corners.into(), 0);
        }
    }
}

/// A single hair, such as a lash: a line on the data that gets thinner to its end.
pub(crate) struct Lash {
    pub line: Vec<Vec3>,
    pub wide: f32,
}

/// Add a single hair at these places. `moves` is what shapes of a face do to it: how far they
/// take it along, and how much they turn it down from its root, in radians.
pub(crate) fn add_lash(
    mesh: &mut Mesh,
    line: &[Vec3],
    wide: f32,
    weights: Weights,
    out: Vec3,
    moves: &[(usize, Vec3, f32)],
) {
    let count = line.len();
    let mut all: Vec<PointId> = Vec::new();
    let mut rows: Vec<Vec<PointId>> = Vec::new();
    for (n, at) in line.iter().enumerate() {
        let way = line[(n + 1).min(count - 1)] - line[n.saturating_sub(1)];
        let along = n as f32 / (count - 1) as f32;
        let half = wide * 0.5 * (1.0 - along * 0.9);
        // Three sides, to be seen from all around.
        let first = way.cross(out).normalize_or(Vec3::X);
        let row = (0..3).map(|side| {
            let turn = glam::Quat::from_axis_angle(way.normalize_or(Vec3::Y), side as f32 * 2.0944);
            mesh.add_point(*at + turn * first * half, weights)
        });
        let row: Vec<PointId> = row.collect();
        all.extend(&row);
        rows.push(row);
    }
    for rows in rows.windows(2) {
        for side in 0..3 {
            let next = (side + 1) % 3;
            let corners = [rows[0][side], rows[0][next], rows[1][next], rows[1][side]];
            mesh.add_face(corners.map(|p| Corner::new(p, Vec2::ZERO)).into(), 0);
        }
    }
    for (shape, by, down) in moves {
        let turn = glam::Quat::from_rotation_x(*down);
        let moved = all.iter().filter_map(|id| {
            let off = mesh.point(*id)?.at - line[0];
            Some((*id, *by + turn * off - off))
        });
        let moved: Vec<_> = moved.collect();
        if let Some(shape) = mesh.shapes.get_mut(*shape) {
            shape.moves.extend(moved);
        }
    }
}

/// The rim of a lid: where lashes grow, from one end to the other.
pub(crate) fn lid(people: &People, left: bool, upper: bool) -> Vec<Vec3> {
    let rim = lid_points(people, left, upper).into_iter();
    rim.map(|point| people.points[point as usize]).collect()
}

/// Which points of the data are at the rim of a lid.
pub(crate) fn lid_points(people: &People, left: bool, upper: bool) -> Vec<u32> {
    let side = if left { 1.0 } else { -1.0 };
    let mut near: BTreeMap<u32, Vec3> = BTreeMap::new();
    for corner in people.mesh("lashes").iter().flatten() {
        let at = people.points[corner[0] as usize];
        let is_upper = at.y > 0.7283 - 0.06 * (at.x.abs() - 0.0185).abs().min(0.0);
        if at.x * side > 0.0 && is_upper == upper {
            near.insert(corner[0], at);
        }
    }
    // Rows of lashes go away from the lid, so its rim is what is the nearest to the eye.
    let middle = Vec3::new(side * 0.0315, 0.7285, 0.1255);
    let mut by_angle: BTreeMap<i32, (u32, Vec3)> = BTreeMap::new();
    for (point, at) in near {
        let turn = (at.y - middle.y).atan2((at.x - middle.x) * side);
        let slot = by_angle
            .entry((turn * 6.0).round() as i32)
            .or_insert((point, at));
        if at.distance(middle) < slot.1.distance(middle) {
            *slot = (point, at);
        }
    }
    let mut rim: Vec<(u32, Vec3)> = by_angle.into_values().collect();
    rim.sort_by(|(_, a), (_, b)| a.x.total_cmp(&b.x));
    rim.into_iter().map(|(point, _)| point).collect()
}

/// The lashes of both eyes.
pub(crate) fn lashes(people: &People, long: f32) -> Vec<Lash> {
    let mut all = Vec::new();
    let mut chance = Chance::new(5);
    for left in [true, false] {
        for upper in [true, false] {
            let side = if left { 1.0 } else { -1.0 };
            let rim = lid(people, left, upper);
            if rim.len() < 2 {
                continue;
            }
            let count = if upper { 96 } else { 40 };
            for n in 0..count {
                let along = (n as f32 + chance.within(0.1, 0.9)) / count as f32;
                let spot = along * (rim.len() - 1) as f32;
                let first = (spot as usize).min(rim.len() - 2);
                let from = rim[first].lerp(rim[first + 1], spot - first as f32);
                // How far to the outside of the face.
                let outer = if left { along } else { 1.0 - along };
                let up = if upper { 1.0 } else { -1.0 };
                let reach = if upper { 0.0085 } else { 0.0034 } * long;
                let reach =
                    reach * (0.45 + 0.55 * (outer * 1.25).min(1.0)) * chance.within(0.7, 1.1);
                let fan = side * (outer - 0.40) * 1.1 + chance.within(-0.16, 0.16);
                let start = Vec3::new(fan * 0.7, up * 0.10, 1.0).normalize();
                let end = Vec3::new(fan, up * if upper { 1.25 } else { 0.75 }, 0.55).normalize();
                let mut at = from;
                let line = (0..6).map(|step| {
                    let here = at;
                    at += start.lerp(end, step as f32 / 4.0) * reach / 5.0;
                    here
                });
                all.push(Lash {
                    line: line.collect(),
                    wide: if upper {
                        chance.within(0.00028, 0.00042)
                    } else {
                        0.00020
                    },
                });
            }
        }
    }
    all
}

/// How far inside of a brow a place of the data is. It begins thin and wide beside the nose,
/// goes up, and ends in a point.
pub(crate) fn arch(at: Vec3) -> f32 {
    let x = at.x.abs();
    let along = (x - 0.0135) / 0.0400;
    let bend = (along / 0.68).min(1.0);
    let middle = 0.7478 + 0.0066 * bend * (2.0 - bend) - 0.0125 * (along - 0.68).max(0.0);
    let wide = 0.0031 * (1.0 - 0.72 * (along - 0.25).max(0.0)) * (0.72 + 1.4 * along).min(1.0);
    let ends = (x - 0.0135).min(0.0535 - x) * 0.9;
    (wide - (at.y - middle).abs()).min(ends).min(at.z - 0.09)
}

/// The hairs of both eyebrows.
pub(crate) fn brows(people: &People) -> Vec<Lash> {
    let mut chance = Chance::new(23);
    let front: Vec<Vec3> = {
        let quads = people.mesh("body").iter();
        let all = quads.flat_map(|quad| {
            let corners = quad.map(|c| people.points[c[0] as usize]);
            // A grid of places on each, as they are few and large.
            (0..7).flat_map(move |a| {
                (0..7).map(move |b| {
                    let (a, b) = (a as f32 / 6.0, b as f32 / 6.0);
                    let low = corners[0].lerp(corners[1], a);
                    low.lerp(corners[3].lerp(corners[2], a), b)
                })
            })
        });
        all.filter(|at| arch(*at) > -0.0008).collect()
    };
    let mut all = Vec::new();
    for from in front {
        let deep = arch(from);
        let side = from.x.signum();
        let along = ((from.x.abs() - 0.0135) / 0.040).clamp(0.0, 1.0);
        // Thinner at the rim, and where it begins.
        let much = (0.60 + (deep + 0.0008) * 420.0) * (0.35 + along * 3.2).min(1.0);
        if chance.next() > much {
            continue;
        }
        let up = 0.62 - along * 1.05 + chance.within(-0.2, 0.2);
        let way = Vec3::new(side * (0.45 + along * 0.6), up, -0.1 - along * 0.35).normalize();
        let reach = chance.within(0.0042, 0.0072) * (1.0 - along * 0.3);
        let from = from + Vec3::new(1.0, 1.0, 0.0) * (noise(from * 900.0) - 0.5) * 0.0018;
        let line = (0..4).map(|step| {
            let far = step as f32 / 3.0;
            let bend = Vec3::new(side * 0.25, -0.35, -0.1) * far * far;
            // Up from the skin, and back to it.
            from + (way * far + bend) * reach + Vec3::Z * 0.0011 * (far * 2.6).min(1.0)
        });
        all.push(Lash {
            line: line.collect(),
            wide: chance.within(0.00020, 0.00032),
        });
    }
    all
}
