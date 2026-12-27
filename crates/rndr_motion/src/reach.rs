//! The maths of a limb that reaches for a point.

use glam::{Quat, Vec2, Vec3};

/// The share of a limb's length that it reaches. Quite straight, it would no
/// longer say which way it bends.
const FARTHEST: f32 = 0.999;
const TINY: f32 = 1e-4;

/// The least turn about `joint` that points `from` at `to`.
pub fn swing(joint: Vec3, from: Vec3, to: Vec3) -> Quat {
    let (from, to) = (from - joint, to - joint);
    if from.length() < TINY || to.length() < TINY {
        return Quat::IDENTITY;
    }
    Quat::from_rotation_arc(from.normalize(), to.normalize())
}

/// How to turn the two parts of a limb so that its end gets to `to`, or as near
/// as it can.
///
/// `limb` is where it starts, bends and ends. It goes on bending the way it
/// does. One that is straight bends towards `forward`.
pub fn bend(limb: [Vec3; 3], to: Vec3, forward: Vec3) -> [Quat; 2] {
    let [start, middle, end] = limb;
    let (upper, lower) = (middle - start, end - middle);
    let (long, short) = (upper.length(), lower.length());
    if long < TINY || short < TINY {
        return [swing(start, end, to); 2];
    }
    // `along` goes from the start to the end, and `out` to the bend.
    let along = (end - start).try_normalize().unwrap_or(upper / long);
    let aside = |way: Vec3| {
        let out = way - along * way.dot(along);
        (out.length() > TINY * way.length()).then(|| out.normalize())
    };
    let bent = aside(upper).filter(|out| upper.dot(*out) > long * 1e-3);
    let out = bent
        .or_else(|| aside(forward))
        .unwrap_or_else(|| along.any_orthonormal_vector());

    // First bend it until the end is as far away as `to` is.
    let nearest = (long - short).abs().max((long + short) * 0.02);
    let far = start.distance(to).min((long + short) * FARTHEST);
    let far = far.max(nearest);
    let ahead = (long * long + far * far - short * short) / (2.0 * far);
    let aside = (long * long - ahead * ahead).max(0.0).sqrt();
    let turn = |was: Vec3, now: Vec2| {
        let was = Vec2::new(was.dot(along), was.dot(out));
        Quat::from_axis_angle(along.cross(out), was.angle_to(now))
    };
    let first = turn(upper, Vec2::new(ahead, aside));
    let second = turn(lower, Vec2::new(far - ahead, -aside));
    // Then point the whole of it.
    let whole = swing(start, start + along, to);
    [whole * first, whole * second]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where the limb is after it reached.
    fn reached(limb: [Vec3; 3], to: Vec3) -> [Vec3; 3] {
        let [first, second] = bend(limb, to, Vec3::Z);
        let middle = limb[0] + first * (limb[1] - limb[0]);
        [limb[0], middle, middle + second * (limb[2] - limb[1])]
    }

    #[test]
    fn a_limb_gets_to_every_place_it_can_and_keeps_its_length() {
        let start = Vec3::new(0.3, 1.5, 0.1);
        let bent = [
            start,
            start + Vec3::new(0.0, -0.4, 0.05),
            start + Vec3::new(0.0, -0.7, 0.0),
        ];
        let lengths = |l: [Vec3; 3]| [l[0].distance(l[1]), l[1].distance(l[2])];
        for i in 0..200 {
            let turn = i as f32 * 0.7;
            let way = Vec3::new(turn.sin(), (turn * 1.3).cos(), (turn * 0.6).sin());
            let far = 0.15 + 0.5 * (i % 10) as f32 / 10.0;
            let to = start + way.normalize() * far;
            let after = reached(bent, to);
            assert!(after[2].distance(to) < 1e-3, "{after:?} {to}");
            for (now, was) in lengths(after).into_iter().zip(lengths(bent)) {
                assert!((now - was).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn it_bends_the_way_it_did_and_stops_at_its_length() {
        let limb = |z: f32| [Vec3::Y, Vec3::new(0.0, 0.5, z), Vec3::ZERO];
        for (z, way) in [(0.02, 1.0), (-0.02, -1.0), (0.0, 1.0)] {
            let up = reached(limb(z), Vec3::Y * 0.3);
            assert!(up[1].z * way > 0.3, "{up:?}");
            let down = reached(limb(z), Vec3::Y * -4.0);
            assert!((0.0..0.01).contains(&down[2].y), "{down:?}");
            assert!(down[1].z * way > 0.0, "it can still tell");
        }
        // Onto its own start, or the end already there: nothing breaks.
        for to in [Vec3::Y, Vec3::ZERO] {
            let turns = bend(limb(0.02), to, Vec3::Z);
            assert!(turns.iter().all(|t| t.is_finite() && t.is_normalized()));
        }
    }
}
