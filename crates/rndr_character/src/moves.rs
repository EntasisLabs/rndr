//! What everyone can do from the start: go around, and fight a bit.
//!
//! Each is made of poses that say which way the limbs point, so it fits someone tall as
//! well as someone small.

use std::f32::consts::{PI, TAU};

use glam::{Quat, Vec3};

use crate::alive::{self, Shows, Still};
use crate::motion::{BoneTrack, Motion};
use crate::real::Chance;
use crate::rig::{BoneId, Rig};

/// Keys in a second.
const RATE: f32 = 30.0;
/// Seconds that someone stands there before it starts over.
const IDLE: f32 = 6.0;

/// An arm, with X away from the body, Y up and Z ahead.
#[derive(Clone, Copy)]
struct Arm {
    upper: Vec3,
    lower: Vec3,
    /// From 0, an open hand, to 1, a fist.
    fist: f32,
}

/// A foot: how far it is from where it rests, in lengths of a leg, and how much the toes
/// point down, in radians.
#[derive(Clone, Copy, Default)]
struct Foot {
    at: Vec3,
    down: f32,
}

/// How someone stands. The first of a pair is the left one.
#[derive(Clone, Copy)]
struct Pose {
    /// How far the hips are from where they rest, in lengths of a leg.
    hips: Vec3,
    /// How the hips and the chest are turned: forward, to the left and over to the right.
    waist: Vec3,
    chest: Vec3,
    head: Vec3,
    arms: [Arm; 2],
    feet: [Foot; 2],
}

const fn v(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

const fn arm(upper: Vec3, lower: Vec3, fist: f32) -> Arm {
    Arm { upper, lower, fist }
}

const HANGS: Arm = arm(v(0.22, -1.0, -0.05), v(0.08, -1.0, 0.28), 0.25);
/// A fist before the face.
const GUARDS: Arm = arm(v(0.25, -0.85, 0.45), v(-0.35, 0.85, 0.55), 1.0);

const STANDS: Pose = Pose {
    hips: v(0.0, -0.01, 0.0),
    waist: Vec3::ZERO,
    chest: Vec3::ZERO,
    head: Vec3::ZERO,
    arms: [HANGS; 2],
    feet: [Foot {
        at: v(-0.05, 0.0, 0.0),
        down: 0.0,
    }; 2],
};

/// Left foot ahead, and fists up.
const READY: Pose = Pose {
    hips: v(0.0, -0.07, 0.0),
    waist: v(0.05, -0.35, 0.0),
    chest: v(0.12, -0.35, 0.0),
    head: v(0.0, 0.0, 0.0),
    arms: [GUARDS; 2],
    feet: [
        Foot {
            at: v(0.02, 0.0, 0.18),
            down: 0.0,
        },
        Foot {
            at: v(0.06, 0.03, -0.2),
            down: 0.3,
        },
    ],
};

impl Pose {
    fn mix(self, to: Self, along: f32) -> Self {
        let mix = |a: Vec3, b: Vec3| a.lerp(b, along);
        let number = |a: f32, b: f32| a + (b - a) * along;
        let arms = [0, 1].map(|n| {
            let (a, b) = (self.arms[n], to.arms[n]);
            Arm {
                upper: mix(a.upper.normalize(), b.upper.normalize()),
                lower: mix(a.lower.normalize(), b.lower.normalize()),
                fist: number(a.fist, b.fist),
            }
        });
        let feet = [0, 1].map(|n| Foot {
            at: mix(self.feet[n].at, to.feet[n].at),
            down: number(self.feet[n].down, to.feet[n].down),
        });
        Self {
            hips: mix(self.hips, to.hips),
            waist: mix(self.waist, to.waist),
            chest: mix(self.chest, to.chest),
            head: mix(self.head, to.head),
            arms,
            feet,
        }
    }
}

/// The bones that the moves need, and how they rest.
struct Doll<'a> {
    rig: &'a Rig,
    /// How long a leg is.
    leg: f32,
}

fn turn(by: Vec3) -> Quat {
    Quat::from_rotation_y(by.y) * Quat::from_rotation_x(by.x) * Quat::from_rotation_z(by.z)
}

const SIDES: [&str; 2] = ["Left", "Right"];

impl<'a> Doll<'a> {
    /// `None` when it isn't a rig of a person of this crate.
    fn new(rig: &'a Rig) -> Option<Self> {
        let mut doll = Self { rig, leg: 0.0 };
        let [hip, foot] = ["LeftUpLeg", "LeftFoot"].map(|name| doll.bone(name));
        doll.leg = hip?.1.distance(foot?.1);
        Some(doll)
    }

    fn bone(&self, name: &str) -> Option<(BoneId, Vec3)> {
        let id = self.rig.find(name)?;
        Some((id, self.rig.bone(id)?.at))
    }

    /// How every bone that isn't as it rests is turned in the scene, the ones above first,
    /// and how far the hips are from where they rest.
    fn solve(&self, pose: &Pose) -> Option<(Vec<(BoneId, Quat)>, Vec3)> {
        let mut turned = Vec::new();
        let waist = turn(pose.waist);
        let chest = turn(pose.chest);
        let (hips, hips_at) = self.bone("Hips")?;
        let shift = pose.hips * self.leg;
        turned.push((hips, waist));
        for (name, share) in [("Spine", 0.33), ("Spine1", 0.67), ("Spine2", 1.0)] {
            turned.push((self.bone(name)?.0, waist.slerp(chest, share)));
        }
        let head = turn(pose.head);
        turned.push((self.bone("Neck")?.0, chest.slerp(head, 0.5)));
        turned.push((self.bone("Head")?.0, head));

        for (n, side) in SIDES.into_iter().enumerate() {
            let out = if n == 0 { 1.0 } else { -1.0 };
            let bone = |name: &str| self.bone(&format!("{side}{name}"));
            // It is turned from how it rests on the chest to where it points.
            let point = |on: Quat, from: Vec3, to: Vec3, way: Vec3| {
                let rests = on * (to - from).normalize_or(Vec3::NEG_Y);
                Quat::from_rotation_arc(rests, way.normalize_or(Vec3::NEG_Y)) * on
            };
            let arm = pose.arms[n];
            let [shoulder, elbow, hand] = ["Arm", "ForeArm", "Hand"].map(bone);
            let (shoulder, elbow, hand) = (shoulder?, elbow?, hand?);
            let mirror = v(out, 1.0, 1.0);
            // Arms go along with the chest.
            let upper = point(chest, shoulder.1, elbow.1, chest * (arm.upper * mirror));
            let lower = point(upper, elbow.1, hand.1, chest * (arm.lower * mirror));
            turned.push((shoulder.0, upper));
            turned.push((elbow.0, lower));
            // Straight on from the arm.
            let knuckle = bone("HandMiddle1")?.1;
            let own = point(lower, hand.1, knuckle, chest * (arm.lower * mirror));
            let own = lower.slerp(own, 0.8);
            turned.push((hand.0, own));
            self.curl(&mut turned, side, own, arm.fist)?;

            // The foot goes where it should, and the knee is ahead of it.
            let foot = pose.feet[n];
            let [hip, knee, ankle] = ["UpLeg", "Leg", "Foot"].map(bone);
            let (hip, knee, ankle) = (hip?, knee?, ankle?);
            let from = hips_at + shift + waist * (hip.1 - hips_at);
            let to = ankle.1 + foot.at * mirror * self.leg;
            let (long, short) = (hip.1.distance(knee.1), knee.1.distance(ankle.1));
            let far = from
                .distance(to)
                .clamp((long - short).abs() + 1e-3, (long + short) * 0.9995);
            let way = (to - from).normalize_or(Vec3::NEG_Y);
            let ahead = waist * v(out * 0.12, 0.0, 1.0);
            let ahead = (ahead - way * ahead.dot(way)).normalize_or(Vec3::Z);
            let along = (long * long - short * short + far * far) / (2.0 * far);
            let bend = (long * long - along * along).max(0.0).sqrt();
            let bent = from + way * along + ahead * bend;
            let thigh = point(waist, hip.1, knee.1, bent - from);
            let shin = point(thigh, knee.1, ankle.1, from + way * far - bent);
            turned.push((hip.0, thigh));
            turned.push((knee.0, shin));
            // Flat on the ground, turned as the hips are.
            let flat = Quat::from_rotation_y(pose.waist.y * 0.5);
            let own = flat * Quat::from_rotation_x(foot.down);
            turned.push((ankle.0, own));
            // Toes stay flat for as long as they can.
            let toes = flat * Quat::from_rotation_x(foot.down * 0.35);
            turned.push((bone("ToeBase")?.0, toes));
        }
        Some((turned, shift))
    }

    /// Where a bone is in the scene, and how it is turned.
    fn joint(&self, turned: &[(BoneId, Quat)], shift: Vec3, name: &str) -> Option<alive::At> {
        let (id, _) = self.bone(name)?;
        let mut line: Vec<BoneId> = self.rig.up(id).collect();
        line.reverse();
        let mut place = self.rig.bone(line[0])?.at + shift;
        let mut turn = Quat::IDENTITY;
        for (n, id) in line.iter().enumerate() {
            if n > 0 {
                place += turn * (self.rig.bone(*id)?.at - self.rig.bone(line[n - 1])?.at);
            }
            let own = turned.iter().find(|(known, _)| known == id);
            turn = own.map_or(turn, |(_, own)| *own);
        }
        Some((place, turn))
    }

    fn curl(
        &self,
        turned: &mut Vec<(BoneId, Quat)>,
        side: &str,
        hand: Quat,
        fist: f32,
    ) -> Option<()> {
        let at = |name: &str| Some(self.bone(&format!("{side}Hand{name}"))?.1);
        let (wrist, first, last) = (at("")?, at("Index1")?, at("Pinky1")?);
        // Fingers bend toward this.
        let palm = (first - wrist)
            .cross(last - wrist)
            .normalize_or(Vec3::NEG_Y);
        let palm = if side == "Left" { palm } else { -palm };
        for finger in ["Index", "Middle", "Ring", "Pinky", "Thumb"] {
            let joints = [1, 2, 3].map(|n| at(&format!("{finger}{n}")));
            let way = (joints[2]? - joints[0]?).normalize_or(Vec3::Z);
            let much = if finger == "Thumb" {
                [0.15, 0.6, 0.7]
            } else {
                [1.25, 1.55, 0.9]
            };
            let axis = way.cross(palm).normalize_or(Vec3::X);
            let mut sum = 0.0;
            for (n, much) in (1..).zip(much) {
                sum += much * fist;
                let bone = self.bone(&format!("{side}Hand{finger}{n}"))?;
                turned.push((bone.0, hand * Quat::from_axis_angle(axis, sum)));
            }
        }
        Some(())
    }

    /// `speed` is how fast it goes ahead over the ground, in lengths of a leg.
    fn motion(
        &self,
        name: &str,
        seconds: f32,
        speed: f32,
        shows: &[Shows],
        pose: impl Fn(f32) -> Pose,
    ) -> Option<Motion> {
        let count = (seconds * RATE).round().max(1.0) as usize;
        let mut tracks: Vec<BoneTrack> = Vec::new();
        let mut stills = Vec::new();
        for key in 0..=count {
            let along = key as f32 / count as f32;
            let time = along * seconds;
            let (turned, shift) = self.solve(&pose(along))?;
            stills.push(Still {
                head: self.joint(&turned, shift, "Head")?,
                chest: self.joint(&turned, shift, "Spine2")?,
            });
            for (n, (id, own)) in turned.iter().enumerate() {
                let up = self.rig.bone(*id)?.parent();
                // Those between, such as the shoulders, do as the one above.
                let up = up.and_then(|up| {
                    self.rig
                        .up(up)
                        .find_map(|up| turned.iter().find(|(known, _)| *known == up))
                });
                let on = up.map_or(Quat::IDENTITY, |(_, on)| *on);
                let mut local = (on.inverse() * *own).normalize();
                if tracks.len() <= n {
                    tracks.push(BoneTrack {
                        bone: *id,
                        ..BoneTrack::default()
                    });
                }
                // The short way from the key before.
                if tracks[n]
                    .turns
                    .last()
                    .is_some_and(|(_, last)| last.dot(local) < 0.0)
                {
                    local = -local;
                }
                tracks[n].turns.push((time, local));
                if n == 0 {
                    tracks[n].shifts.push((time, shift));
                }
            }
        }
        let breeze = |key: usize| {
            let turn = key as f32 / count as f32 * TAU;
            v(
                0.55 * turn.sin(),
                0.0,
                0.35 * (turn * 2.0).cos() - speed * self.leg,
            )
        };
        tracks.extend(alive::swing(
            self.rig,
            &stills,
            seconds / count as f32,
            breeze,
        ));
        for side in SIDES {
            // Someone looks where they go, and not where their head points.
            let looks = stills.iter().enumerate().map(|(key, still)| {
                let time = key as f32 / count as f32 * seconds;
                (time, turn(alive::looks(still.head.1)))
            });
            tracks.push(BoneTrack {
                bone: self.bone(&format!("{side}Eye"))?.0,
                turns: looks.collect(),
                shifts: Vec::new(),
            });
        }
        let shapes = shows.iter().map(|(shape, keys)| {
            let keys = keys.iter().map(|(at, much)| (at * seconds, *much));
            ((*shape).to_owned(), keys.collect())
        });
        Some(Motion {
            name: name.to_owned(),
            bones: tracks,
            shapes: shapes.collect(),
        })
    }
}

impl Doll<'_> {
    /// Have someone who only stands there blink and look around a bit.
    fn waits(&self, idle: &mut Motion) {
        // Two people who stand beside each other don't do it together.
        let mut chance = Chance::new(self.leg.to_bits());
        let mut at = |from: f32, to: f32| chance.within(from, to) * IDLE;
        let blinks = [at(0.08, 0.20), at(0.42, 0.55), at(0.80, 0.92)];
        idle.shapes
            .push(("Blink".to_owned(), alive::blinks(&blinks)));
        // Eyes jump from one place to the next, often when they blink.
        let off = [
            (0.0, Vec3::ZERO),
            (blinks[0], v(0.02, 0.17, 0.0)),
            (at(0.28, 0.36), v(-0.03, 0.05, 0.0)),
            (blinks[1], v(0.04, -0.16, 0.0)),
            (at(0.62, 0.72), v(0.0, 0.02, 0.0)),
            (blinks[2], Vec3::ZERO),
        ];
        let eyes = SIDES.map(|side| self.bone(&format!("{side}Eye")).map(|(id, _)| id));
        for track in &mut idle.bones {
            if !eyes.contains(&Some(track.bone)) {
                continue;
            }
            for (time, own) in &mut track.turns {
                let after = off.partition_point(|(at, _)| *at <= *time).max(1);
                *own = turn(off[after - 1].1) * *own;
            }
        }
    }
}

/// Going around: `along` is from one step of the left foot to its next.
fn goes(along: f32, step: f32, lift: f32, stays: f32, lean: f32, swing: f32) -> Pose {
    let mut pose = STANDS;
    let foot = |along: f32| {
        let along = along.rem_euclid(1.0);
        if along < stays {
            // On the ground, it goes back as fast as the ground does.
            let t = along / stays;
            let last = ((t - 0.6) / 0.4).max(0.0);
            Foot {
                at: v(
                    -0.06,
                    last * last * 0.12 * lift.min(1.0),
                    step * (1.0 - 2.0 * t),
                ),
                down: last * last * 0.75 - 0.22 * (1.0 - t * 5.0).max(0.0),
            }
        } else {
            let t = (along - stays) / (1.0 - stays);
            let ahead = t * t * (3.0 - 2.0 * t);
            let up = (t * PI).sin();
            Foot {
                at: v(
                    -0.06,
                    (0.12 * lift.min(1.0)) * (1.0 - t).powi(2) + 0.13 * lift * up,
                    step * (2.0 * ahead - 1.0),
                ),
                down: 0.75 * (1.0 - t).powi(2) - 0.22 * t.powi(4)
                    + 0.35 * up * (lift - 1.0).max(0.0),
            }
        }
    };
    pose.feet = [foot(along), foot(along + 0.5)];
    let turn = along * TAU;
    // Lowest when both feet are down, and highest between that. When running it is so in
    // the middle of each step instead.
    let bob = if stays > 0.5 {
        -(turn * 2.0).cos() * 0.018 - 0.03
    } else {
        ((turn - 0.35 * TAU) * 2.0).cos() * 0.03 - 0.07
    };
    pose.hips = v((turn - stays * PI).cos() * 0.018, bob, 0.0);
    let twist = turn.cos();
    pose.waist = v(lean * 0.6, -0.12 * twist, 0.0);
    pose.chest = v(lean, 0.16 * twist * (1.0 + swing), 0.0);
    pose.head = v(lean * 0.2, 0.0, 0.0);
    // Each arm goes along with the other leg.
    pose.arms = [-twist, twist].map(|ahead| {
        let runs = (lift - 1.0).clamp(0.0, 1.0);
        let fore = v(0.0, -1.0, 0.25 + 0.2 * ahead).lerp(v(-0.25, 0.35 + 0.35 * ahead, 1.0), runs);
        arm(
            v(0.2, -1.0, swing * ahead - 0.15 * runs),
            fore,
            0.3 + 0.6 * runs,
        )
    });
    pose
}

/// From one pose to the next, each with when it is. It slows down at each.
fn through(keys: &[(f32, Pose)], along: f32) -> Pose {
    let after = keys.partition_point(|(at, _)| *at <= along);
    match (after.checked_sub(1).map(|n| keys[n]), keys.get(after)) {
        (Some((from, a)), Some((to, b))) => {
            let t = (along - from) / (to - from);
            a.mix(*b, t * t * (3.0 - 2.0 * t))
        }
        (Some((_, pose)), None) => pose,
        (None, Some((_, pose))) => *pose,
        (None, None) => STANDS,
    }
}

/// All moves, for a rig of a person. It is empty for others.
pub(crate) fn all(rig: &Rig) -> Vec<Motion> {
    let Some(doll) = Doll::new(rig) else {
        return Vec::new();
    };
    let foot = |x, y, z, down| Foot {
        at: v(x, y, z),
        down,
    };
    let idle = |along: f32| {
        // Twice in it.
        let breath = (along * TAU * 2.0).sin();
        let mut pose = STANDS;
        pose.hips = v(0.0, -0.012 - 0.004 * breath, 0.0);
        pose.chest = v(-0.015 * breath, 0.02 * (along * TAU).cos(), 0.0);
        pose.head = v(0.015 * breath, 0.04 * (along * TAU).cos(), 0.0);
        for arm in &mut pose.arms {
            arm.upper.x += 0.015 * breath;
            arm.lower.z += 0.02 * breath;
        }
        pose
    };

    let mut crouch = STANDS;
    crouch.hips = v(0.0, -0.22, -0.05);
    crouch.chest = v(0.4, 0.0, 0.0);
    crouch.arms = [arm(v(0.25, -0.8, -0.6), v(0.1, -0.9, 0.2), 0.5); 2];
    let mut rises = STANDS;
    rises.chest = v(-0.05, 0.0, 0.0);
    rises.arms = [arm(v(0.45, 0.1, 0.8), v(0.1, 0.7, 0.7), 0.4); 2];
    rises.feet = [foot(-0.03, 0.10, 0.05, 0.6), foot(-0.03, 0.05, -0.12, 0.8)];
    let mut floats = rises;
    floats.arms = [arm(v(0.9, 0.1, 0.2), v(0.7, 0.3, 0.5), 0.2); 2];
    floats.feet = [foot(-0.02, 0.25, 0.16, 0.2), foot(-0.02, 0.20, -0.15, 0.7)];
    let jump = [
        (0.0, crouch),
        (0.25, rises),
        (0.55, floats),
        (0.85, rises),
        (1.0, crouch),
    ];

    // With the right fist.
    let mut draws = READY;
    draws.waist = v(0.05, -0.55, 0.0);
    draws.chest = v(0.05, -0.75, 0.0);
    draws.arms[1] = arm(v(0.5, -0.5, -0.65), v(0.0, 0.1, 1.0), 1.0);
    let mut strikes = READY;
    strikes.hips = v(0.0, -0.09, 0.11);
    strikes.waist = v(0.1, 0.35, 0.0);
    strikes.chest = v(0.2, 0.75, 0.0);
    // The chest is turned to the left, so this is ahead.
    strikes.arms[1] = arm(v(0.62, 0.12, 0.8), v(0.60, 0.10, 0.8), 1.0);
    strikes.feet[1].down = 0.6;
    let punch = [
        (0.0, READY),
        (0.22, draws),
        (0.42, strikes),
        (0.55, strikes),
        (1.0, READY),
    ];

    // With the right leg.
    let mut lifts = READY;
    lifts.hips = v(0.06, -0.03, 0.03);
    lifts.waist = v(-0.1, 0.1, 0.0);
    lifts.chest = v(-0.05, 0.1, 0.0);
    lifts.feet = [foot(-0.03, 0.0, 0.05, 0.0), foot(-0.05, 0.52, 0.22, 0.4)];
    let mut kicks = lifts;
    kicks.waist = v(-0.35, 0.3, 0.0);
    kicks.chest = v(-0.3, 0.2, 0.0);
    kicks.feet[1] = foot(-0.10, 0.78, 0.95, -0.7);
    let kick = [
        (0.0, READY),
        (0.25, lifts),
        (0.42, kicks),
        (0.52, kicks),
        (0.7, lifts),
        (1.0, READY),
    ];

    // Once around, with the arms out.
    let spin = |along: f32| {
        let t = ((along - 0.15) / 0.6).clamp(0.0, 1.0);
        let t = t * t * (3.0 - 2.0 * t);
        let mut out = READY;
        out.hips = v(0.0, -0.1, 0.0);
        out.arms = [arm(v(1.0, 0.0, 0.1), v(1.0, 0.0, 0.2), 1.0); 2];
        let keys = [(0.0, READY), (0.2, out), (0.72, out), (1.0, READY)];
        let mut pose = through(&keys, along);
        for part in [&mut pose.waist, &mut pose.chest, &mut pose.head] {
            part.y += t * TAU;
        }
        // The feet go around below, so that the legs aren't wrung.
        let around = Quat::from_rotation_y(t * TAU);
        for (n, foot) in pose.feet.iter_mut().enumerate() {
            let out = if n == 0 { 1.0 } else { -1.0 };
            let rests = v(0.24 * out, 0.0, 0.0);
            let at = around * (rests + foot.at * v(out, 1.0, 1.0));
            foot.at = (at - rests) * v(out, 1.0, 1.0);
            foot.at.y += 0.05 * (t * TAU * 2.0).sin().abs();
        }
        pose
    };

    // From over the right shoulder, down to the left.
    let mut raised = READY;
    raised.waist = v(0.0, -0.4, 0.0);
    raised.chest = v(-0.1, -0.7, 0.0);
    raised.arms[1] = arm(v(0.7, 0.75, -0.2), v(-0.1, 0.8, -0.6), 1.0);
    let mut cuts = READY;
    cuts.hips = v(0.0, -0.12, 0.08);
    cuts.waist = v(0.15, 0.3, 0.0);
    cuts.chest = v(0.35, 0.7, 0.0);
    cuts.arms[1] = arm(v(0.1, -0.35, 0.9), v(-0.35, -0.5, 0.8), 1.0);
    let mut follows = cuts;
    follows.chest = v(0.4, 0.95, 0.0);
    follows.arms[1] = arm(v(-0.45, -0.75, 0.45), v(-0.8, -0.6, 0.1), 1.0);
    let slash = [
        (0.0, READY),
        (0.3, raised),
        (0.46, cuts),
        (0.6, follows),
        (1.0, READY),
    ];

    // With both hands, from above.
    let mut heaves = READY;
    heaves.hips = v(0.0, -0.01, -0.03);
    heaves.waist = v(-0.1, 0.0, 0.0);
    heaves.chest = v(-0.3, 0.0, 0.0);
    heaves.arms = [arm(v(0.25, 1.0, 0.1), v(-0.25, 0.8, -0.5), 1.0); 2];
    let mut slams = READY;
    slams.hips = v(0.0, -0.25, 0.05);
    slams.waist = v(0.4, 0.0, 0.0);
    slams.chest = v(0.75, 0.0, 0.0);
    slams.head = v(0.2, 0.0, 0.0);
    slams.arms = [arm(v(-0.05, -0.1, 1.0), v(-0.15, -0.35, 0.9), 1.0); 2];
    let slam = [
        (0.0, READY),
        (0.38, heaves),
        (0.52, slams),
        (0.7, slams),
        (1.0, READY),
    ];

    let mut covers = READY;
    covers.hips = v(0.0, -0.13, -0.03);
    covers.chest = v(0.25, -0.1, 0.0);
    covers.head = v(0.2, 0.0, 0.0);
    covers.arms = [arm(v(0.1, -0.35, 0.95), v(-0.25, 1.0, 0.1), 1.0); 2];
    let block = |along: f32| {
        let mut pose = covers;
        pose.hips.y -= 0.006 * (along * TAU).sin();
        pose
    };

    let mut reels = STANDS;
    reels.hips = v(0.0, -0.08, -0.10);
    reels.waist = v(-0.1, 0.1, 0.0);
    reels.chest = v(-0.4, 0.35, 0.12);
    reels.head = v(-0.45, 0.45, 0.15);
    reels.arms = [
        arm(v(0.7, -0.5, 0.4), v(0.4, 0.2, 0.9), 0.3),
        arm(v(0.8, -0.4, 0.2), v(0.5, -0.1, 0.8), 0.3),
    ];
    reels.feet = [foot(0.0, 0.0, 0.05, 0.0), foot(0.02, 0.02, -0.25, 0.3)];
    let hurt = [(0.0, STANDS), (0.2, reels), (0.45, reels), (1.0, STANDS)];

    let cheer = |along: f32| {
        let mut up = STANDS;
        let bounce = (along * TAU * 2.0).sin().abs();
        up.hips.y = -0.06 + 0.07 * bounce;
        for foot in &mut up.feet {
            foot.down = 0.45 * bounce;
            foot.at.y = 0.05 * bounce;
        }
        up.chest = v(-0.12, 0.0, 0.0);
        up.head = v(-0.2, 0.0, 0.0);
        up.arms = [arm(v(0.5, 1.0, 0.0), v(0.15, 1.0, 0.1 + 0.2 * bounce), 1.0); 2];
        through(
            &[(0.0, STANDS), (0.15, up), (0.85, up), (1.0, STANDS)],
            along,
        )
    };

    // With all they have, and at once.
    let fierce: &[Shows] = &[
        (
            "Brows down",
            &[(0.0, 0.25), (0.25, 0.9), (0.6, 0.9), (1.0, 0.25)],
        ),
        (
            "Grit teeth",
            &[(0.0, 0.0), (0.3, 0.55), (0.55, 0.55), (0.9, 0.0)],
        ),
        ("Squint", &[(0.0, 0.2), (0.3, 0.5), (0.6, 0.5), (1.0, 0.2)]),
    ];
    let leaps: &[Shows] = &[
        (
            "Brows up",
            &[(0.1, 0.0), (0.4, 0.5), (0.7, 0.5), (1.0, 0.0)],
        ),
        (
            "Mouth open",
            &[(0.1, 0.0), (0.4, 0.15), (0.7, 0.15), (1.0, 0.0)],
        ),
    ];
    let covered: &[Shows] = &[
        ("Brows down", &[(0.0, 0.8), (1.0, 0.8)]),
        ("Squint", &[(0.0, 0.6), (1.0, 0.6)]),
    ];
    let aches: &[Shows] = &[
        (
            "Blink",
            &[(0.0, 0.0), (0.15, 0.9), (0.45, 0.9), (0.75, 0.0)],
        ),
        ("Worried", &[(0.0, 0.0), (0.2, 0.9), (0.6, 0.9), (1.0, 0.0)]),
        (
            "Grit teeth",
            &[(0.0, 0.0), (0.2, 0.7), (0.5, 0.7), (0.9, 0.0)],
        ),
    ];
    let glad: &[Shows] = &[
        ("Smile", &[(0.0, 0.0), (0.15, 0.6), (0.85, 0.6), (1.0, 0.0)]),
        (
            "Mouth open",
            &[(0.1, 0.0), (0.2, 0.25), (0.75, 0.25), (0.9, 0.0)],
        ),
        (
            "Brows up",
            &[(0.0, 0.0), (0.15, 0.5), (0.8, 0.5), (1.0, 0.0)],
        ),
    ];

    let moves = [
        doll.motion("Idle", IDLE, 0.0, &[], idle),
        doll.motion("Walk", 1.0, 1.1, &[], |t| {
            goes(t, 0.34, 0.8, 0.6, 0.04, 0.45)
        }),
        doll.motion("Run", 0.62, 4.6, &[], |t| {
            goes(t, 0.52, 2.0, 0.36, 0.28, 0.85)
        }),
        doll.motion("Jump", 0.9, 0.0, leaps, |t| through(&jump, t)),
        doll.motion("Punch", 0.6, 0.0, fierce, |t| through(&punch, t)),
        doll.motion("Kick", 0.8, 0.0, fierce, |t| through(&kick, t)),
        doll.motion("Spin", 0.9, 0.0, fierce, spin),
        doll.motion("Slash", 0.8, 0.0, fierce, |t| through(&slash, t)),
        doll.motion("Slam", 1.1, 0.0, fierce, |t| through(&slam, t)),
        doll.motion("Block", 1.0, 0.0, covered, block),
        doll.motion("Hurt", 0.6, 0.0, aches, |t| through(&hurt, t)),
        doll.motion("Cheer", 2.0, 0.0, glad, cheer),
    ];
    let mut moves: Vec<Motion> = moves.into_iter().flatten().collect();
    if let Some(idle) = moves.first_mut() {
        doll.waits(idle);
    }
    moves
}
