//! How someone made of shapes walks, runs, jumps and punches. There is no animation
//! for it, so it is worked out: feet go over the floor as fast as the rest goes ahead,
//! and knees bend to reach them.

use std::f32::consts::{PI, TAU};

use super::super::quat;
use super::blocks::smooth;
use super::*;

/// How long it takes to get into a jump, and out of it.
const LIFT: f32 = 0.12;
const LAND: f32 = 0.16;

/// How it goes. Lengths are in how high the hips are above the ankles.
struct Gait {
    /// The part of a stride that a foot is on the floor for, which is more than half
    /// in a walk, and how far ahead it is put.
    stands: f32,
    reach: f32,
    /// How high a foot is lifted, and turned with its toes down, in radians.
    lift: f32,
    toes: f32,
    /// How much lower the hips are, and how far above that they are in the middle of a
    /// step.
    low: f32,
    bob: f32,
    /// How far arms swing, how bent they are, and how far the chest leans.
    arms: f32,
    elbows: f32,
    lean: f32,
}

const WALKS: Gait = Gait {
    stands: 0.55,
    reach: 0.42,
    lift: 0.13,
    toes: 0.5,
    low: 0.07,
    bob: 0.025,
    arms: 0.45,
    elbows: 0.25,
    lean: 0.04,
};
const RUNS: Gait = Gait {
    stands: 0.34,
    reach: 0.48,
    lift: 0.42,
    toes: 0.9,
    low: 0.09,
    // Over the foot is the lowest.
    bob: -0.04,
    arms: 0.85,
    elbows: 1.45,
    lean: 0.2,
};

/// A part, and its turn on what it is attached to when it stands still.
#[derive(Clone, Copy)]
struct Part {
    id: ObjectId,
    turn: Quat,
}

struct Leg {
    thigh: Part,
    shin: Part,
    foot: Part,
    /// From the hip to the knee, and from there to the ankle.
    long: [f32; 2],
    /// Where the ankle is from the hip when it stands: ahead, and down.
    ankle: Vec2,
    /// The turn of the foot from the hips.
    flat: Quat,
}

struct Arm {
    upper: Part,
    lower: Part,
    /// 1 for the left one, which is toward +X, and -1 for the right one.
    side: f32,
}

/// The arms and legs of a figure made of shapes, which are found by their names.
pub struct Limbs {
    root: ObjectId,
    legs: [Leg; 2],
    arms: Vec<Arm>,
    chest: Option<Part>,
    paces: [f32; 2],
    /// Where in a stride the left foot is, from 0 to 1. It comes down at 0.
    stride: f32,
    /// How much it walks, and how much of that is running.
    moves: f32,
    runs: f32,
    /// How much it is in the air, and where in the jump.
    air: f32,
    flight: f32,
    /// Seconds.
    rests: f32,
}

impl Limbs {
    /// The limbs of what is attached to `root` in `stage`, as they are on `frame`.
    /// `paces` is how fast it walks and runs. `None` without two legs that hang down,
    /// or when the timeline moves any limb, since that is how it is meant to go then.
    pub fn new(
        stage: &Document,
        own: &HashSet<ObjectId>,
        root: ObjectId,
        frame: u32,
        paces: [f32; 2],
    ) -> Option<Self> {
        let find = |name: &str, on: ObjectId| {
            let mut all = stage.objects.iter();
            all.find(|o| o.parent == Some(on) && own.contains(&o.id) && is_called(&o.name, name))
        };
        let part = |object: &Object| Part {
            id: object.id,
            turn: quat(object.rotation.at(frame as f32)),
        };
        let place = |object: &Object| object.position.at(frame as f32);
        let leg = |side: &str| {
            let thigh = find(&format!("{side} thigh"), root)?;
            let shin = find(&format!("{side} shin"), thigh.id)?;
            let foot = find(&format!("{side} foot"), shin.id)?;
            let [knee, ankle] = [shin, foot].map(place);
            let hangs = |bone: Vec3| -bone.y > bone.length() * 0.9;
            if !hangs(knee) || !hangs(ankle) {
                return None;
            }
            let [thigh, shin, foot] = [thigh, shin, foot].map(part);
            let at = thigh.turn * (knee + shin.turn * ankle);
            let long = [knee, ankle].map(Vec3::length);
            // Someone who sits doesn't stand on them.
            (-at.y > (long[0] + long[1]) * 0.6).then_some(Leg {
                long,
                ankle: Vec2::new(at.z, -at.y),
                flat: thigh.turn * shin.turn * foot.turn,
                thigh,
                shin,
                foot,
            })
        };
        let legs = [leg("left")?, leg("right")?];
        let chest = find("chest", root);
        let on = chest.map_or(root, |chest| chest.id);
        let arm = |(name, side): (&str, f32)| {
            let upper = find(&format!("{name} upper arm"), on)?;
            let lower = find(&format!("{name} forearm"), upper.id)?;
            Some(Arm {
                upper: part(upper),
                lower: part(lower),
                side,
            })
        };
        let arms: Vec<Arm> = [("left", 1.0), ("right", -1.0)]
            .into_iter()
            .filter_map(arm)
            .collect();
        let chest = chest.map(part);

        let mut moved = legs
            .iter()
            .flat_map(|leg| [leg.thigh, leg.shin, leg.foot])
            .chain(arms.iter().flat_map(|arm| [arm.upper, arm.lower]))
            .chain(chest);
        let is_keyed = |part: Part| {
            let object = stage.object(part.id);
            object.is_some_and(|o| !o.rotation.keys().is_empty() || !o.position.keys().is_empty())
        };
        if moved.any(is_keyed) {
            return None;
        }
        Some(Self {
            root,
            legs,
            arms,
            chest,
            paces,
            stride: 0.0,
            moves: 0.0,
            runs: 0.0,
            air: 0.0,
            flight: 0.0,
            rests: 0.0,
        })
    }

    pub fn can_punch(&self) -> bool {
        self.arms.iter().any(|arm| arm.side < 0.0)
    }

    fn mix(&self, of: fn(&Gait) -> f32) -> f32 {
        of(&WALKS) + (of(&RUNS) - of(&WALKS)) * self.runs
    }

    /// Let time go by. The numbers are those of [`Cast::go_on`].
    pub fn go_on(&mut self, passed: f32, speed: f32, flight: Option<f32>) -> Option<f32> {
        self.rests += passed;
        if let Some(flight) = flight {
            self.flight = flight;
            self.air = (self.air + passed / LIFT).min(1.0);
            return None;
        }
        self.air = (self.air - passed / LAND).max(0.0);
        let [walk, run] = self.paces;
        self.moves = (speed / walk).clamp(0.0, 1.0);
        self.runs = ((speed - walk) / (run - walk)).clamp(0.0, 1.0);
        // While a foot stands it goes from as far ahead to as far behind.
        let high = (self.legs[0].ankle.y + self.legs[1].ankle.y) * 0.5;
        let long = 2.0 * self.mix(|g| g.reach) * high / self.mix(|g| g.stands);
        // Slow steps are shorter, and not much slower.
        let by = passed * speed / (long * self.moves.max(0.4));
        let was = self.stride;
        self.stride = (was + by).fract();
        // Shuffling into place isn't walking.
        let trod = speed > walk * 0.4 && ((was + by) * 2.0).floor() > (was * 2.0).floor();
        trod.then_some(0.5 + 0.5 * self.runs)
    }

    /// Pose its objects, once the first one is where it goes. `swing` is what
    /// it hits with, and `guards` whether it holds its arms up.
    pub fn show(&self, objects: &mut [Object], swing: Option<Swing>, guards: bool) {
        let (turns, up) = self.pose(swing, guards);
        for object in objects {
            if object.id == self.root {
                let at = object.position.at(0.0);
                object.position = Track::new(at + Vec3::Y * up);
            } else if let Some((_, turn)) = turns.iter().find(|(id, _)| *id == object.id) {
                object.rotation = Track::new(degrees_near(*turn, Vec3::ZERO));
            }
        }
    }

    /// The turn of each part, and how much higher the first is.
    fn pose(&self, swing: Option<Swing>, guards: bool) -> (Vec<(ObjectId, Quat)>, f32) {
        let air = smooth(self.air);
        let mut turns = Vec::with_capacity(11);
        let high = (self.legs[0].ankle.y + self.legs[1].ankle.y) * 0.5;
        // It is over the left foot in the middle of that one's step.
        let kicks = matches!(swing, Some(("kick", _)));
        let spins = matches!(swing, Some(("spin", _)));
        let swing = swing.map(|(_, along)| along.clamp(0.0, 3.0));
        let over = (2.0 * TAU * (self.stride - self.mix(|g| g.stands) * 0.5)).cos();
        let down = self.mix(|g| g.low) - self.mix(|g| g.bob) * over;
        let down = down * high * self.moves * (1.0 - air);
        // The right arm is drawn back, and then goes ahead with the shoulder.
        let stop = |stops: [[f32; 3]; 4]| {
            swing.map_or([0.0; 3], |along| {
                let from = (along as usize).min(2);
                let part = smooth(along - from as f32);
                [0, 1, 2].map(|i| stops[from][i] + (stops[from + 1][i] - stops[from][i]) * part)
            })
        };
        let blow = if kicks {
            stop([[0.0; 3], [-0.5, -1.4, 0.3], [0.5, -0.8, -0.3], [0.0; 3]])
        } else {
            stop([[0.0; 3], [0.8, -1.9, -0.35], [-1.55, -0.05, 0.5], [0.0; 3]])
        };
        let leg_goes = stop([[0.0; 3], [-0.7, 1.9, 0.2], [-1.6, 0.1, 0.1], [0.0; 3]]);
        let hits = swing.map_or(0.0, |along| {
            smooth((along * 3.0).clamp(0.0, 1.0)) * smooth((3.0 - along).clamp(0.0, 1.0))
        });
        for (leg, off) in self.legs.iter().zip([0.0, 0.5]) {
            let (ahead, lift, toes) = self.step((self.stride + off).fract());
            let ankle = Vec2::new(
                leg.ankle.x * (1.0 - self.moves) + ahead * leg.ankle.y * self.moves,
                leg.ankle.y - down - lift * leg.ankle.y * self.moves,
            );
            let bends = leg.reach(ankle);
            let foot = turn_x(toes * self.moves - bends[0] - bends[1]) * leg.flat;
            let on_foot = [turn_x(bends[0]), turn_x(bends[1]), foot];
            // One knee goes up, and both legs are down again for the landing.
            let up = 1.0 - 0.7 * self.flight * self.flight;
            let [hip, knee] = if off == 0.0 { [-1.0, 1.4] } else { [0.05, 0.8] };
            let leaps = [turn_x(hip * up), turn_x(knee * up), turn_x(0.4 * up)];
            // How it stands is as it was posed.
            let goes = (self.moves * 4.0).min(1.0);
            for (at, part) in [leg.thigh, leg.shin, leg.foot].into_iter().enumerate() {
                let turn = part.turn.slerp(on_foot[at], goes).slerp(leaps[at], air);
                // The right leg kicks, from the knee.
                let own = if kicks && off > 0.0 { hits } else { 0.0 };
                let turn = turn.slerp(turn_x(leg_goes[at]), own);
                turns.push((part.id, turn));
            }
        }

        let ahead = (TAU * self.stride).cos() * self.moves * (1.0 - air);
        let breath = (self.rests * 2.0).sin() * (1.0 - self.moves);
        for arm in &self.arms {
            // Each goes against the leg on its side.
            let swings = ahead * arm.side * self.mix(|g| g.arms) + breath * 0.03;
            let bent = -self.mix(|g| g.elbows) * self.moves - 0.5 * air;
            let own = if arm.side < 0.0 && !spins { hits } else { 0.0 };
            let upper = swings * (1.0 - own) + blow[0] * own - 0.4 * air * (1.0 - own);
            let lower = bent * (1.0 - own) + blow[1] * own;
            let out = 0.6 * air * (1.0 - own);
            // Both arms go out in a spin, and up before the face in a guard.
            let (upper, lower, out) = if guards {
                (-0.75, -2.0, -0.25)
            } else if spins {
                let rest = 1.0 - hits;
                (upper * rest, lower * rest, out * rest + 1.45 * hits)
            } else {
                (upper, lower, out)
            };
            let out = Quat::from_rotation_z(arm.side * out);
            turns.push((arm.upper.id, out * turn_x(upper) * arm.upper.turn));
            turns.push((arm.lower.id, turn_x(lower) * arm.lower.turn));
        }
        if let Some(chest) = self.chest {
            let twist = ahead * 0.12 * (1.0 - hits) + blow[2] * hits;
            let lean = self.mix(|g| g.lean) * self.moves + breath * 0.012;
            let turn = turn_x(lean) * Quat::from_rotation_y(twist) * chest.turn;
            turns.push((chest.id, turn));
        }
        (turns, -down)
    }

    /// Where a foot is in its stride: how far ahead of the hip and how high, and how far
    /// its toes are down.
    fn step(&self, along: f32) -> (f32, f32, f32) {
        let stands = self.mix(|g| g.stands);
        let reach = self.mix(|g| g.reach);
        if along < stands {
            return (reach * (1.0 - 2.0 * along / stands), 0.0, 0.0);
        }
        let part = (along - stands) / (1.0 - stands);
        // It leaves the floor and comes down as fast as it goes there.
        let slope = -2.0 * reach * (1.0 - stands) / stands;
        let (two, three) = (part * part, part * part * part);
        let ahead =
            -reach * (4.0 * three - 6.0 * two + 1.0) + slope * (2.0 * three - 3.0 * two + part);
        let lift = (PI * part.powf(0.8)).sin();
        let toes = (PI * part).sin() * (1.0 - 1.4 * part);
        (
            ahead,
            lift * self.mix(|g| g.lift),
            toes * self.mix(|g| g.toes),
        )
    }
}

impl Leg {
    /// How far the hip and the knee turn to have the ankle there: ahead, and down.
    fn reach(&self, ankle: Vec2) -> [f32; 2] {
        let [upper, lower] = self.long;
        let far = ankle.length();
        let far = far.clamp(
            (upper - lower).abs() * 1.01 + 1e-4,
            (upper + lower) * 0.9999,
        );
        let corner = |a: f32, b: f32, across: f32| {
            let cos = (a * a + b * b - across * across) / (2.0 * a * b);
            cos.clamp(-1.0, 1.0).acos()
        };
        // Knees go ahead.
        let hip = (-ankle.x).atan2(ankle.y) - corner(upper, far, lower);
        [hip, PI - corner(upper, lower, far)]
    }
}

/// A turn that takes what hangs down toward the back.
fn turn_x(radians: f32) -> Quat {
    Quat::from_rotation_x(radians)
}

/// Whether `name` is `part`, whatever number comes after it.
fn is_called(name: &str, part: &str) -> bool {
    let name = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == ' ');
    name.eq_ignore_ascii_case(part)
}

#[cfg(test)]
mod tests;
