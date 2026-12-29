//! How clothes are sewn: seams, the threads beside them, and folds.

use glam::{Vec2, Vec3, Vec4};

use super::canvas::{each_dot, Canvas};
use super::{noise, ramp};
use crate::material::Maps;
use crate::people::{People, Quad};
use crate::wear::{Cut, Garment, Where};

const SIZE: usize = 2048;
/// How large a dot is on the body, in metres. The data has its pictures about that large.
const DOT: f32 = 1.05 / SIZE as f32;

/// Where two pieces of cloth meet: how far that is, and how far along it one is.
type Seam = (f32, f32);

fn line(at: Vec2, from: Vec2, to: Vec2) -> Seam {
    let way = to - from;
    let along = ((at - from).dot(way) / way.length_squared()).clamp(0.0, 1.0);
    (at.distance(from + way * along), along * way.length())
}

fn seams(garment: &Garment, place: Where) -> Vec<Seam> {
    let Where { at, arm, is_arm } = place;
    let x = at.x.abs();
    let front = at.z > 0.02;
    let sleeve = arm * 0.23;
    let mut all: Vec<Seam> = Vec::new();
    let hem = garment.ends_at();
    let cut = garment.cut;
    let is_top = matches!(
        cut,
        Cut::Tank
            | Cut::Tee
            | Cut::Shirt
            | Cut::Jacket
            | Cut::Hoodie
            | Cut::Blazer
            | Cut::Turtleneck
    );
    let is_heavy = matches!(cut, Cut::Jacket | Cut::Hoodie | Cut::Blazer);
    if is_top {
        if is_arm < 0.5 && (x > 0.085 || at.y > 0.50) {
            all.push(((at.z - 0.004).abs(), at.y + x));
        }
        if cut != Cut::Tank {
            all.push(((sleeve - 0.026).abs(), at.y + at.z));
        }
        if arm > 0.12 {
            // Below the arm, from the side of the body to the wrist.
            let cuff = garment.sleeve_end() * 0.23 - if is_heavy { 0.045 } else { 0.018 };
            all.push(((sleeve - cuff).abs(), at.y + at.z + x));
        }
        if let Some(hem) = hem.filter(|_| is_arm < 0.5) {
            let band = if is_heavy { 0.040 } else { 0.018 };
            all.push(((at.y - hem - band).abs(), x + at.z));
        }
        if is_heavy && is_arm < 0.5 {
            if front {
                all.push(((x - 0.068).abs(), at.y));
                all.push(((at.y - 0.478 - 0.10 * (x - 0.1)).abs(), x));
                let on = Vec2::new(x, at.y);
                all.push(line(on, Vec2::new(0.083, 0.275), Vec2::new(0.118, 0.165)));
            } else {
                all.push((x, at.y));
                all.push(((at.y - 0.455).abs(), x));
            }
        }
    }
    if matches!(cut, Cut::Trousers | Cut::Leggings | Cut::Skirt) {
        if x > 0.10 || at.y < -0.12 {
            all.push(((at.z + 0.004).abs(), at.y));
        }
        if at.y > -0.10 && cut != Cut::Skirt {
            all.push((x, at.y));
        }
        all.push(((at.y - 0.130).abs(), x + at.z));
        if let Some(hem) = hem {
            all.push(((at.y - hem - 0.018).abs(), x + at.z));
        }
        if cut == Cut::Trousers && front {
            let on = Vec2::new(x, at.y);
            all.push(line(on, Vec2::new(0.075, 0.128), Vec2::new(0.140, 0.045)));
            // Knees have a dart on each side.
            all.push(line(on, Vec2::new(0.16, -0.36), Vec2::new(0.125, -0.365)));
        }
    }
    all
}

/// Ridges as cloth has them that hangs: narrow above and wide below, from 0 to 1.
fn ridges(at: Vec3) -> f32 {
    let bent = at
        + Vec3::new(
            noise(at * 0.7),
            noise(at * 0.7 + 5.0),
            noise(at * 0.7 + 9.0),
        ) * 0.9;
    let off = (noise(bent) - 0.5) / 0.13;
    1.0 / (1.0 + off * off)
}

/// How far out large folds are at a place, in metres.
pub(crate) fn folds(garment: &Garment, place: Where) -> f32 {
    let Where { at, arm, is_arm } = place;
    let much = match garment.cut {
        Cut::Tank | Cut::Turtleneck => 0.0016,
        Cut::Tee | Cut::Shirt => 0.0040,
        Cut::Jacket | Cut::Hoodie => 0.0075,
        Cut::Blazer => 0.0030,
        Cut::Trousers | Cut::Skirt => 0.0055,
        _ => return 0.0,
    };
    let loose = 0.5 + garment.loose.clamp(0.0, 1.0);
    let sleeve = arm * 0.23;
    // Down a body, and across an arm, where the elbow has the most.
    let body = ridges(Vec3::new(at.x * 19.0, at.y * 8.0, at.z * 19.0));
    let elbow = 0.45 + 0.9 * (-((arm - 1.0) / 0.35).powi(2)).exp() + 0.5 * ramp(1.6, 2.0, arm);
    let along = ridges(Vec3::new(
        sleeve * 34.0,
        at.z * 11.0 + sleeve * 9.0,
        at.x * 9.0,
    )) * elbow;
    // They gather over a band.
    let low = garment.ends_at().map_or(0.0, |hem| {
        (-((at.y - hem - 0.065) / 0.05).powi(2)).exp() * 0.8
    });
    let is_arm = ramp(0.3, 0.7, is_arm);
    much * loose * (body * (0.55 + low) * (1.0 - is_arm) + along * is_arm)
}

/// Pictures of how a garment is sewn, for what of the data it is cut from. `is_arm` is how much
/// arms move each point.
pub(crate) fn maps(garment: &Garment, quads: &[Quad], is_arm: impl Fn(u32) -> f32) -> Maps {
    let people = People::get();
    let mut high = vec![f32::NAN; SIZE * SIZE];
    let half = SIZE / 2;
    let mut color = Canvas::new(half, half, Vec4::ONE);
    let has_threads = !matches!(garment.cut, Cut::Leggings | Cut::Tank | Cut::Turtleneck);
    each_dot(people, quads, SIZE, is_arm, |dot, at, is_arm| {
        let place = Where::with_arm(at, is_arm);
        let (mut up, mut dark) = (0.0, 0.0_f32);
        for (far, along) in seams(garment, place) {
            if far > 0.03 {
                continue;
            }
            let bell = |x: f32, wide: f32| (-(x / wide) * (x / wide)).exp();
            let groove = bell(far, 0.0011);
            // It is drawn together a bit all along.
            let drawn = bell(far, 0.012) * noise(Vec3::new(along * 160.0, far * 40.0, at.x * 9.0));
            up += 0.0010 * bell(far - 0.0055, 0.0042) - 0.0017 * groove + 0.0009 * drawn;
            dark = dark.max(groove * 0.42);
            if has_threads {
                let on = bell(far - 0.0062, 0.00055);
                let stitch = ramp(0.0, 0.12, (along / 0.0046).rem_euclid(1.0) - 0.22) * on;
                up += 0.00045 * stitch - 0.0004 * on;
                dark = dark.max(0.30 * on * (1.0 - stitch));
            }
        }
        up += 0.0005 * ridges(at * 30.0);
        high[dot] = up;
        let worn = 0.96 + 0.06 * noise(at * 60.0);
        let small = &mut color.dots[(dot / SIZE / 2) * half + dot % SIZE / 2];
        *small = Vec3::splat((worn * (1.0 - dark)).min(small.x)).extend(1.0);
    });
    let mut bumps = Canvas::new(SIZE, SIZE, Vec4::new(0.5, 0.5, 1.0, 1.0));
    for y in 1..SIZE - 1 {
        for x in 1..SIZE - 1 {
            let at = y * SIZE + x;
            let slope = |a: usize, b: usize| {
                let by = (high[a] - high[b]) / (2.0 * DOT);
                if by.is_finite() {
                    by
                } else {
                    0.0
                }
            };
            // Up in the picture is up in the map.
            let out = Vec3::new(slope(at - 1, at + 1), slope(at + SIZE, at - SIZE), 1.0);
            let out = out.normalize() * 0.5 + 0.5;
            bumps.dots[at] = out.extend(1.0);
        }
    }
    Maps {
        color: Some(color.picture(true, false)),
        bumps: Some(bumps.picture(false, false)),
        ..Maps::default()
    }
}
