//! What isn't cut from the body: a hood, headphones and a band for hair.

use std::f32::consts::{PI, TAU};

use glam::{Vec2, Vec3};

use super::make::{Beside, Done, Maker};
use crate::material::{Finish, Material, Stuff};
use crate::mesh::{Corner, Mesh, PointId, Weights};
use crate::real::comb::Head;
use crate::wear::{Cut, Garment};

/// A place between others that is on a smooth line through all of them.
fn smooth(line: &[Vec2], along: f32) -> Vec2 {
    let last = line.len() - 1;
    let at = (along * last as f32).clamp(0.0, last as f32);
    let from = (at as usize).min(last - 1);
    let t = at - from as f32;
    let pick = |n: isize| line[(from as isize + n).clamp(0, last as isize) as usize];
    let [a, b, c, d] = [pick(-1), pick(0), pick(1), pick(2)];
    0.5 * ((2.0 * b)
        + (c - a) * t
        + (2.0 * a - 5.0 * b + 4.0 * c - d) * t * t
        + (3.0 * b - a - 3.0 * c + d) * t * t * t)
}

/// Join rows of points that are all as long. `around` joins the ends of each too.
fn join(mesh: &mut Mesh, rows: &[Vec<(PointId, Vec2)>], around: bool) {
    for rows in rows.windows(2) {
        let count = rows[0].len();
        for n in 0..if around { count } else { count - 1 } {
            let next = (n + 1) % count;
            let corners = [rows[0][n], rows[0][next], rows[1][next], rows[1][n]];
            mesh.add_face(corners.map(|(p, uv)| Corner::new(p, uv)).into(), 0);
        }
    }
}

/// A strap along a line of places, each with the way out: as wide and as thick as `size`.
fn strap(mesh: &mut Mesh, line: &[(Vec3, Vec3)], size: impl Fn(f32) -> Vec2, weights: Weights) {
    const SIDES: usize = 16;
    let last = line.len() - 1;
    let rows = line.iter().enumerate().map(|(n, (at, out))| {
        let way = line[(n + 1).min(last)].0 - line[n.saturating_sub(1)].0;
        let across = way.cross(*out).normalize_or(Vec3::Z);
        let along = n as f32 / last as f32;
        let half = size(along) * 0.5;
        let row = (0..SIDES).map(|side| {
            let turn = side as f32 / SIDES as f32 * TAU;
            // Between round and square.
            let soft = |n: f32| n.signum() * n.abs().powf(0.55);
            let place = *at + across * soft(turn.cos()) * half.x + *out * soft(turn.sin()) * half.y;
            (
                mesh.add_point(place, weights),
                Vec2::new(turn.cos() * half.x, along * 0.4),
            )
        });
        row.collect::<Vec<_>>()
    });
    let rows: Vec<_> = rows.collect();
    join(mesh, &rows, true);
    for (row, is_first) in [(rows.first(), true), (rows.last(), false)] {
        let mut row: Vec<_> = row.into_iter().flatten().copied().collect();
        if is_first {
            row.reverse();
        }
        mesh.add_face(
            row.into_iter().map(|(p, uv)| Corner::new(p, uv)).collect(),
            0,
        );
    }
}

/// Something round that is turned around X, at the side of a head: how far out, and how wide.
fn turned(mesh: &mut Mesh, middle: Vec3, side: f32, line: &[(f32, f32)], weights: Weights) {
    const SIDES: usize = 40;
    let rows = line.iter().map(|(out, wide)| {
        let row = (0..SIDES).map(|n| {
            let turn = n as f32 / SIDES as f32 * TAU * side;
            // A bit higher than wide, as ears are.
            let at = Vec3::new(out * side, turn.sin() * wide * 1.12, -turn.cos() * wide);
            (mesh.add_point(middle + at, weights), Vec2::new(*wide, *out))
        });
        row.collect::<Vec<_>>()
    });
    let rows: Vec<_> = rows.collect();
    join(mesh, &rows, true);
}

impl Maker {
    /// The hood of a jacket, that hangs down behind the neck.
    pub(super) fn hood(&self, garment: &Garment, layer: u8, is_real: bool) -> Done {
        /// What it looks like from the side, from the neck over the top and down the back: how
        /// far out it is, and how far up.
        const SIDE: [(f32, f32); 9] = [
            (0.002, -0.030),
            (0.000, 0.005),
            (0.006, 0.038),
            (0.020, 0.058),
            (0.040, 0.057),
            (0.058, 0.036),
            (0.068, 0.004),
            (0.070, -0.030),
            (0.070, -0.060),
        ];
        let side: Vec<Vec2> = SIDE.iter().map(|(out, up)| Vec2::new(*out, *up)).collect();
        let (around, down) = if is_real { (72, 34) } else { (36, 17) };
        let head = Head::new(self.people);
        let spine = Weights::of(self.bone("Spine2"));
        let mut mesh = Mesh::new();
        let middle = Vec3::new(0.0, 0.592, 0.012);
        let rows = (0..=around).map(|n| {
            let share = n as f32 / around as f32 * 2.0 - 1.0;
            // From one side of the front, behind the neck, to the other.
            let turn = share * 2.36;
            let way = Vec3::new(turn.sin(), 0.0, -turn.cos());
            let back = (0.5 + 0.5 * (share * PI).cos()).powf(0.8);
            let size = 0.42 + 0.58 * back;
            let row = (0..=down).map(|m| {
                let along = m as f32 / down as f32;
                let bend = smooth(&side, (along * 1.45).min(1.0));
                let hangs = ((along - 0.66) / 0.34).max(0.0);
                let mut at = middle + way * (Vec3::new(0.066, 0.0, 0.060) * way.abs()).length();
                at.y -= 0.030 * (1.0 - back);
                at += way * bend.x * size + Vec3::Y * bend.y * size;
                // To a point in the middle of the back.
                at.y -= hangs * (0.018 + 0.125 * back.powi(3));
                at += way * -0.022 * hangs.powi(3);
                // Folds that run down, more of them where it hangs.
                let fold = (turn * 5.0 + 1.3 * (turn * 2.0).sin()).sin() * 0.6
                    + (turn * 11.0 + along * 2.0).sin() * 0.4;
                at += way * fold * 0.0035 * (along * 2.0).min(1.0) * (0.4 + 0.6 * back);
                let least = if along < 0.22 {
                    0.010
                } else {
                    garment.off(at) + 0.008
                };
                let (place, near) = self.lifted(&head, at, least * (1.0 - 0.25 * hangs.powi(4)));
                let weights = Weights::mix([(&near, 0.6), (&spine, 0.4)]);
                (
                    mesh.add_point(place, weights),
                    Vec2::new(turn * 0.09, along * 0.25),
                )
            });
            row.collect::<Vec<_>>()
        });
        let rows: Vec<_> = rows.collect();
        join(&mut mesh, &rows, false);
        // A neck and shoulders are quite apart, and cloth goes from one to the other evenly.
        mesh.relax(if is_real { 14 } else { 4 }, 0.5);
        let mut material = garment.finish.material("Hood");
        material.two_sided = true;
        if is_real {
            material.stuff = Stuff::Cloth;
        }
        Done {
            mesh,
            material,
            layer,
            hides: false,
        }
    }

    /// Where a place beside the data is on them, when it is that far off at least.
    fn lifted(&self, head: &Head, at: Vec3, least: f32) -> (Vec3, Weights) {
        let (out, off) = head.out(at);
        let at = at + out * (least - off).max(0.0);
        let Some(Beside {
            at: place, near, ..
        }) = self.beside(head, at)
        else {
            return (at, Weights::of(self.bone("Neck")));
        };
        let own = near.iter();
        let own = own.map(|(id, share)| (&self.weights[id.0 as usize], *share));
        (place, Weights::mix(own))
    }

    /// Things that a head has on, which don't bend.
    pub(super) fn head_gear(&self, garment: &Garment, layer: u8) -> Vec<Done> {
        /// The middle of an ear of the data.
        const EAR: Vec3 = Vec3::new(0.0, 0.720, 0.052);
        let bone = Weights::of(self.bone("Head"));
        let ear = self.ear;
        let (from, to) = (self.people.points[ear], self.now[ear]);
        let grown = self.head_size();
        let wide = to.x.abs() / from.x.abs();
        // The same for all of it, so that it stays round.
        let place = |at: Vec3| {
            let off = (at - from.with_x(0.0)) * grown;
            Vec3::new(at.x * wide, to.y + off.y, to.z + off.z)
        };
        let part = |mut mesh: Mesh, material: Material| {
            mesh.shift(|_, point| place(point.at) - point.at);
            Done {
                mesh,
                material,
                layer,
                hides: false,
            }
        };
        // From one ear over the hair to the other, and a bit to the front.
        let over = |high: f32, wide: f32, front: f32| -> Vec<(Vec3, Vec3)> {
            let line = (0..=40).map(|n| {
                let turn = n as f32 / 40.0 * PI;
                let out = Vec3::new(turn.cos(), turn.sin(), 0.0);
                let up = turn.sin();
                let at = Vec3::new(out.x * wide, EAR.y + 0.030 + up * high, EAR.z + front * up);
                (at, (out / Vec3::new(wide, high, 1.0)).normalize())
            });
            line.collect()
        };
        let own = garment.finish.material(garment.cut.name());
        if garment.cut == Cut::Headband {
            let mut mesh = Mesh::new();
            let size = |along: f32| {
                let ends = (along * (1.0 - along) * 4.0).powf(0.7);
                Vec2::new(0.012 + 0.018 * ends, 0.004)
            };
            strap(&mut mesh, &over(0.1035, 0.0850, 0.040), size, bone);
            return vec![part(mesh, own)];
        }
        let dark = Finish::new(0.07, 0.07, 0.08, 0.0, 0.6);
        let metal = Finish::new(0.72, 0.72, 0.75, 1.0, 0.28);
        let [mut band, mut pads, mut shells, mut rims, mut lights] = [(); 5].map(|()| Mesh::new());
        let line = over(0.1165, 0.0935, -0.010);
        strap(&mut band, &line, |_| Vec2::new(0.022, 0.0065), bone);
        let inner: Vec<_> = line[9..=31]
            .iter()
            .map(|(at, out)| (*at - *out * 0.005, *out))
            .collect();
        strap(&mut pads, &inner, |_| Vec2::new(0.026, 0.008), bone);
        for side in [1.0, -1.0] {
            const PAD: [(f32, f32); 7] = [
                (0.071, 0.020),
                (0.070, 0.028),
                (0.073, 0.0345),
                (0.079, 0.0375),
                (0.086, 0.0375),
                (0.090, 0.0350),
                (0.091, 0.0300),
            ];
            const SHELL: [(f32, f32); 9] = [
                (0.0895, 0.0300),
                (0.0895, 0.0345),
                (0.0905, 0.0355),
                (0.0985, 0.0350),
                (0.1035, 0.0325),
                (0.1055, 0.0290),
                (0.1058, 0.0245),
                (0.1050, 0.0235),
                (0.1040, 0.0232),
            ];
            const LIGHT: [(f32, f32); 3] = [(0.1040, 0.0234), (0.1046, 0.0222), (0.1040, 0.0208)];
            const RIM: [(f32, f32); 6] = [
                (0.1035, 0.0210),
                (0.1062, 0.0204),
                (0.1068, 0.0190),
                (0.1060, 0.0120),
                (0.1056, 0.0050),
                (0.1056, 0.0),
            ];
            turned(&mut pads, EAR, side, &PAD, bone);
            turned(&mut shells, EAR, side, &SHELL, bone);
            turned(&mut lights, EAR, side, &LIGHT, bone);
            turned(&mut rims, EAR, side, &RIM, bone);
            // What holds it.
            let top = line[if side > 0.0 { 0 } else { line.len() - 1 }].0;
            let arm = [
                (top + Vec3::new(0.001 * side, 0.022, 0.0), Vec3::X * side),
                (top + Vec3::new(0.004 * side, 0.004, 0.0), Vec3::X * side),
                (EAR + Vec3::new(0.0985 * side, 0.020, 0.0), Vec3::X * side),
            ];
            strap(&mut rims, &arm, |_| Vec2::new(0.014, 0.005), bone);
        }
        let glow = Finish::new(0.55, 0.85, 1.0, 0.0, 0.4).material("Headphone light");
        let glow = Material {
            glow: glow.color,
            ..glow
        };
        vec![
            part(band, own.clone()),
            part(pads, dark.material("Headphone pads")),
            part(
                shells,
                Material {
                    name: "Headphone shells".into(),
                    ..own
                },
            ),
            part(rims, metal.material("Headphone metal")),
            part(lights, glow),
        ]
    }
}
