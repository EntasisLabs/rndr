//! What people do without thinking about it: their hair swings, they blink and look around, and
//! their faces show what they are up to.

use std::f32::consts::TAU;

use glam::{Quat, Vec3};

use crate::hair::Hair;
use crate::motion::BoneTrack;
use crate::real::ramp;
use crate::rig::{BoneId, Rig};

/// Hair that hangs and swings, and where on the data its joints are.
pub(crate) struct Hanging {
    /// What its bones are called, from the head down.
    pub bones: &'static [&'static str],
    pub at: &'static [Vec3],
    /// Which way it can't go, as there is someone, and whether that is their head or their
    /// back.
    blocked: Vec3,
    by_head: bool,
    /// How far it can be bent, in radians.
    most: f32,
}

const fn v(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

/// Everyone has these, whatever their hair is like, so that all can do the same moves.
pub(crate) const HANGING: [Hanging; 3] = [
    Hanging {
        bones: &["HairBack1", "HairBack2", "HairBack3"],
        at: &[
            v(0.0, 0.775, -0.105),
            v(0.0, 0.680, -0.115),
            v(0.0, 0.585, -0.115),
        ],
        blocked: Vec3::Z,
        by_head: false,
        most: 1.2,
    },
    Hanging {
        bones: &["LeftHair1", "LeftHair2"],
        at: &[v(0.074, 0.740, 0.088), v(0.070, 0.675, 0.092)],
        blocked: Vec3::NEG_X,
        by_head: true,
        most: 0.55,
    },
    Hanging {
        bones: &["RightHair1", "RightHair2"],
        at: &[v(-0.074, 0.740, 0.088), v(-0.070, 0.675, 0.092)],
        blocked: Vec3::X,
        by_head: true,
        most: 0.55,
    },
];

/// Which bones move hair at a place of the data, and by how much. What is left goes with the
/// head and the body.
pub(crate) fn swings(hair: Hair, at: Vec3) -> Vec<(&'static str, f32)> {
    let is_loose = matches!(hair, Hair::Bob | Hair::Long);
    let ahead = if is_loose {
        ramp(0.035, 0.080, at.z)
    } else {
        ramp(0.055, 0.075, at.z)
    };
    let at_side = ahead * ramp(0.030, 0.050, at.x.abs()) * ramp(0.740, 0.690, at.y);
    let at_back = match hair {
        // Only what is tied, and not what lies on the head.
        Hair::Ponytail => ramp(-0.088, -0.112, at.z),
        // Shoulders are in the way of some of it.
        Hair::Bob | Hair::Long => 0.65 * (1.0 - ahead) * ramp(0.725, 0.620, at.y),
        _ => 0.0,
    };
    let [back, left, right] = &HANGING;
    let side = if at.x > 0.0 { left } else { right };
    let mut all = Vec::new();
    for (hanging, much) in [(back, at_back), (side, at_side)] {
        // From one bone to the next, a bit above and below the joint.
        let after = |n: usize| {
            let joint = hanging.at.get(n);
            joint.map_or(0.0, |joint| ramp(joint.y + 0.03, joint.y - 0.03, at.y))
        };
        for (n, bone) in hanging.bones.iter().enumerate() {
            let from = if n == 0 { 1.0 } else { after(n) };
            let share = much * (from - after(n + 1));
            if share > 0.0 {
                all.push((*bone, share));
            }
        }
    }
    all
}

/// Where a bone is in the scene, and how it is turned.
pub(crate) type At = (Vec3, Quat);

/// Where the head and the chest are at a key of a move.
#[derive(Clone, Copy)]
pub(crate) struct Still {
    pub head: At,
    pub chest: At,
}

/// Seconds that hair swings before anyone looks, so that a move ends as it begins.
const SETTLES: f32 = 5.0;
/// Steps from one key to the next.
const STEPS: usize = 4;
/// How fast it swings back and forth, in radians a second, and how soon that ends.
const FAST: f32 = 9.5;
const ENDS: f32 = 5.0;
/// The fastest it can be turned, in radians a second.
const SOONEST: f32 = 9.0;
/// How much wind takes it along.
const TAKEN: f32 = 1.5;

/// How hair swings in a move that goes on and on. `stills` are `step` seconds apart, with the
/// first again at the end. `wind` is that at each of them.
pub(crate) fn swing(
    rig: &Rig,
    stills: &[Still],
    step: f32,
    wind: impl Fn(usize) -> Vec3,
) -> Vec<BoneTrack> {
    let rests = |name: &str| rig.find(name).and_then(|id| Some(rig.bone(id)?.at));
    let (Some(head), Some(chest)) = (rests("Head"), rests("Spine2")) else {
        return Vec::new();
    };
    let count = stills.len().saturating_sub(1);
    if count == 0 {
        return Vec::new();
    }
    let rounds = (SETTLES / (step * count as f32)).ceil() as usize;
    let mut all = Vec::new();
    for hanging in &HANGING {
        let bones: Option<Vec<BoneId>> = hanging.bones.iter().map(|name| rig.find(name)).collect();
        let Some(bones) = bones else { continue };
        let mut joints: Vec<Vec3> = bones
            .iter()
            .filter_map(|id| Some(rig.bone(*id)?.at))
            .collect();
        // The last one is as long as that before it.
        let last = joints.len() - 1;
        joints.push(joints[last] * 2.0 - joints[last - 1]);

        let on_head = |still: &Still, at: Vec3| still.head.0 + still.head.1 * (at - head);
        let mut now: Vec<Vec3> = joints.iter().map(|at| on_head(&stills[0], *at)).collect();
        let mut speed = vec![Vec3::ZERO; now.len()];
        let ways = now.windows(2);
        let ways = ways.map(|two| (two[1] - two[0]).normalize_or(Vec3::NEG_Y));
        let mut ways: Vec<Vec3> = ways.collect();
        let mut tracks: Vec<BoneTrack> = bones
            .iter()
            .map(|bone| BoneTrack {
                bone: *bone,
                ..BoneTrack::default()
            })
            .collect();
        for key in 0..=rounds * count {
            let still = &stills[key % count];
            if key >= (rounds - 1) * count {
                let time = (key - (rounds - 1) * count) as f32 * step;
                let mut on = still.head.1;
                for (n, track) in tracks.iter_mut().enumerate() {
                    let way = on * (joints[n + 1] - joints[n]).normalize_or(Vec3::NEG_Y);
                    let goes = (now[n + 1] - now[n]).normalize_or(way);
                    let turn = Quat::from_rotation_arc(way, goes) * on;
                    let mut own = (on.inverse() * turn).normalize();
                    if track.turns.last().is_some_and(|(_, l)| l.dot(own) < 0.0) {
                        own = -own;
                    }
                    track.turns.push((time, own));
                    on = turn;
                }
            }
            let next = &stills[key % count + 1];
            let wind = wind(key % count);
            for part in 1..=STEPS {
                let along = part as f32 / STEPS as f32;
                let mix = |a: At, b: At| (a.0.lerp(b.0, along), a.1.slerp(b.1, along));
                let still = Still {
                    head: mix(still.head, next.head),
                    chest: mix(still.chest, next.chest),
                };
                let passed = step / STEPS as f32;
                now[0] = on_head(&still, joints[0]);
                let ahead = (still.head.1 * Vec3::Z).with_y(0.0);
                let faces = Quat::from_rotation_y(ahead.x.atan2(ahead.z));
                for n in 1..now.len() {
                    let rest = joints[n] - joints[n - 1];
                    let long = rest.length();
                    let follows = still.head.1 * rest / long;
                    // It hangs down, but isn't quite loose where it grows.
                    let hangs = (faces * rest / long).lerp(follows, 0.3);
                    let wish = now[n - 1] + hangs.normalize_or(follows) * long;
                    let pull = (wish - now[n]) * FAST * FAST - speed[n] * ENDS + wind * TAKEN;
                    let was = now[n];
                    let mut to = was + (speed[n] + pull * passed) * passed;

                    let (from, turn, rests) = if hanging.by_head {
                        (still.head.0, still.head.1, head)
                    } else {
                        (still.chest.0, still.chest.1, chest)
                    };
                    let into = turn * hanging.blocked;
                    let too_far =
                        (to - from).dot(into) - (joints[n] - rests).dot(hanging.blocked) - 0.004;
                    to -= into * too_far.max(0.0);

                    // Air doesn't let it whip around in no time.
                    let was_way = ways[n - 1];
                    let mut way = (to - now[n - 1]).normalize_or(follows);
                    let turned = was_way.angle_between(way);
                    if turned > SOONEST * passed {
                        let turn = Quat::from_rotation_arc(was_way, way);
                        way = Quat::IDENTITY.slerp(turn, SOONEST * passed / turned) * was_way;
                    }
                    let bent = follows.angle_between(way);
                    if bent > hanging.most {
                        let back = Quat::from_rotation_arc(way, follows);
                        way = Quat::IDENTITY.slerp(back, 1.0 - hanging.most / bent) * way;
                    }
                    ways[n - 1] = way;
                    now[n] = now[n - 1] + way * long;
                    speed[n] = (now[n] - was) / passed;
                }
            }
        }
        for track in &mut tracks {
            if let (Some((_, first)), Some((_, last))) =
                (track.turns.first().copied(), track.turns.last_mut())
            {
                *last = if last.dot(first) < 0.0 { -first } else { first };
            }
        }
        all.extend(tracks);
    }
    all
}

/// How strong a shape of the face is over time, with how far along a move that is.
pub(crate) type Shows = (&'static str, &'static [(f32, f32)]);

/// The keys of a face that blinks `at` these seconds.
pub(crate) fn blinks(at: &[f32]) -> Vec<(f32, f32)> {
    let blink = |at: &f32| {
        // They close faster than they open.
        [(-0.08, 0.0), (0.0, 1.0), (0.04, 1.0), (0.18, 0.0)].map(|(by, much)| (at + by, much))
    };
    at.iter().flat_map(blink).collect()
}

/// How far eyes are turned in a head that is turned by `head`, to look ahead all the same.
pub(crate) fn looks(head: Quat) -> Vec3 {
    let ahead = head.inverse() * Vec3::Z;
    let side = ahead.x.atan2(ahead.z);
    let up = ahead.y.clamp(-1.0, 1.0).asin();
    // There is nothing to look at behind someone.
    let can = ramp(TAU * 0.25, TAU * 0.12, side.abs());
    v(
        -up.clamp(-0.22, 0.22) * can,
        side.clamp(-0.42, 0.42) * can,
        0.0,
    )
}
