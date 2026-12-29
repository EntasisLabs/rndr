//! The short sounds of a game, made as they are played.

use std::f64::consts::{PI, TAU};

use rndr_motion::PlayEvent;

/// A part of a sound, which goes from one pitch to another while it fades.
struct Layer {
    kind: Kind,
    /// When it starts and how long it is, in seconds.
    start: f64,
    length: f64,
    /// In hertz.
    from: f64,
    to: f64,
    loud: f64,
}

#[derive(Clone, Copy)]
enum Kind {
    /// With this much of its overtones. None is round, and more is rough.
    Tone(f64),
    /// Noise that has little above its pitch, for what is hit.
    Hiss,
    /// The same, but coming and going, for what goes by.
    Swish,
}
use Kind::{Hiss, Swish, Tone};

const fn layer(kind: Kind, start: f64, length: f64, [from, to]: [f64; 2], loud: f64) -> Layer {
    Layer {
        kind,
        start,
        length,
        from,
        to,
        loud,
    }
}

const COIN: &[Layer] = &[
    layer(Tone(0.2), 0.0, 0.1, [988.0; 2], 0.16),
    layer(Tone(0.2), 0.07, 0.4, [1319.0; 2], 0.2),
];
const HURT: &[Layer] = &[
    layer(Tone(0.6), 0.0, 0.35, [340.0, 90.0], 0.2),
    layer(Tone(0.4), 0.0, 0.14, [150.0, 55.0], 0.26),
    layer(Hiss, 0.0, 0.09, [2400.0, 500.0], 0.2),
];
const JUMP: &[Layer] = &[
    layer(Tone(0.1), 0.0, 0.18, [260.0, 560.0], 0.12),
    layer(Swish, 0.0, 0.16, [500.0, 1300.0], 0.1),
];
const LAND: &[Layer] = &[
    layer(Hiss, 0.0, 0.12, [1100.0, 250.0], 0.16),
    layer(Tone(0.2), 0.0, 0.14, [105.0, 45.0], 0.26),
];
const CHECKPOINT: &[Layer] = &[
    layer(Tone(0.2), 0.0, 0.2, [587.0; 2], 0.16),
    layer(Tone(0.2), 0.12, 0.45, [880.0; 2], 0.18),
];
const DOOR: &[Layer] = &[
    layer(Tone(0.7), 0.0, 0.9, [110.0, 60.0], 0.18),
    layer(Hiss, 0.0, 0.8, [420.0, 160.0], 0.24),
    layer(Hiss, 0.78, 0.14, [900.0, 200.0], 0.26),
];
const WIN: &[Layer] = &[
    layer(Tone(0.3), 0.0, 0.3, [523.0; 2], 0.18),
    layer(Tone(0.3), 0.13, 0.3, [659.0; 2], 0.18),
    layer(Tone(0.3), 0.26, 0.3, [784.0; 2], 0.18),
    layer(Tone(0.3), 0.39, 1.0, [1047.0; 2], 0.2),
    layer(Tone(0.3), 0.39, 1.0, [659.0; 2], 0.12),
];
const LOSE: &[Layer] = &[
    layer(Tone(0.3), 0.0, 0.4, [392.0; 2], 0.2),
    layer(Tone(0.3), 0.25, 0.4, [311.0; 2], 0.2),
    layer(Tone(0.4), 0.5, 1.1, [262.0, 247.0], 0.24),
];

// Through the air, on something, and down.
const PUNCH: &[Layer] = &[layer(Swish, 0.0, 0.17, [700.0, 1900.0], 0.24)];
const STRIKE: &[Layer] = &[
    layer(Hiss, 0.0, 0.06, [3000.0, 900.0], 0.3),
    layer(Tone(0.3), 0.0, 0.16, [190.0, 55.0], 0.34),
];
const BEAT: &[Layer] = &[
    layer(Hiss, 0.0, 0.1, [2600.0, 500.0], 0.26),
    layer(Tone(0.4), 0.0, 0.34, [200.0, 42.0], 0.34),
    layer(Tone(0.3), 0.08, 0.45, [520.0, 130.0], 0.1),
];
const HIT: &[Layer] = &[
    layer(Hiss, 0.0, 0.07, [2700.0, 700.0], 0.28),
    layer(Tone(0.5), 0.0, 0.2, [230.0, 70.0], 0.3),
];
const GUARD: &[Layer] = &[
    layer(Hiss, 0.0, 0.05, [1500.0, 500.0], 0.24),
    layer(Tone(0.2), 0.0, 0.12, [130.0, 80.0], 0.26),
];
const RISE: &[Layer] = &[
    layer(Tone(0.2), 0.0, 0.2, [392.0; 2], 0.16),
    layer(Tone(0.2), 0.1, 0.2, [523.0; 2], 0.16),
    layer(Tone(0.2), 0.2, 0.4, [784.0; 2], 0.18),
];
const NOTICE: &[Layer] = &[
    layer(Tone(0.4), 0.0, 0.09, [440.0; 2], 0.13),
    layer(Tone(0.4), 0.09, 0.2, [659.0; 2], 0.15),
];

const STEP: &[Layer] = &[
    layer(Hiss, 0.0, 0.1, [1700.0, 400.0], 0.13),
    layer(Tone(0.1), 0.0, 0.07, [115.0, 60.0], 0.12),
];
// A crate, which is hollow.
const BUMP: &[Layer] = &[
    layer(Hiss, 0.0, 0.05, [2200.0, 700.0], 0.18),
    layer(Tone(0.5), 0.0, 0.17, [185.0, 95.0], 0.2),
];
const SWING: &[Layer] = &[layer(Swish, 0.0, 0.5, [260.0, 620.0], 0.4)];

/// What `event` sounds like `seconds` after it, or nothing when that is over. What
/// happens often is a little different for each `turn`.
pub fn at(event: PlayEvent, turn: u32, seconds: f64) -> Option<f32> {
    let layers = match event {
        PlayEvent::Coin => COIN,
        PlayEvent::Hurt => HURT,
        PlayEvent::Jumped => JUMP,
        PlayEvent::Landed => LAND,
        PlayEvent::Checkpoint => CHECKPOINT,
        PlayEvent::Door => DOOR,
        PlayEvent::Won => WIN,
        PlayEvent::Lost => LOSE,
        PlayEvent::Punched => PUNCH,
        PlayEvent::Struck => STRIKE,
        PlayEvent::Beaten => BEAT,
        PlayEvent::Noticed => NOTICE,
        PlayEvent::Hit => HIT,
        PlayEvent::Blocked => GUARD,
        PlayEvent::Revived => RISE,
        PlayEvent::Stepped => STEP,
        PlayEvent::Bumped => BUMP,
        PlayEvent::Swung => SWING,
        _ => return None,
    };
    let varies = [
        PlayEvent::Stepped,
        PlayEvent::Bumped,
        PlayEvent::Punched,
        PlayEvent::Struck,
        PlayEvent::Hit,
        PlayEvent::Blocked,
        PlayEvent::Swung,
    ];
    let pitch = if varies.contains(&event) {
        1.0 + 0.12 * random(i64::from(turn), 7)
    } else {
        1.0
    };
    let end = layers.iter().map(|l| l.start + l.length);
    let end = end.fold(0.0, f64::max);
    let heard = layers.iter().map(|l| l.at(seconds - l.start, pitch, turn));
    (seconds < end).then(|| heard.sum::<f64>() as f32)
}

impl Layer {
    fn at(&self, seconds: f64, pitch: f64, turn: u32) -> f64 {
        if !(0.0..self.length).contains(&seconds) {
            return 0.0;
        }
        let along = seconds / self.length;
        // Coming in at once, or stopping before it is silent, would click.
        let fade = match self.kind {
            Swish => (along * PI).sin().powi(2),
            Tone(_) | Hiss => (seconds / 0.004).min(1.0) * (1.0 - along).powi(2),
        };
        let turns = pitch * (self.from + (self.to - self.from) * along / 2.0) * seconds;
        let wave = |times: f64| (turns * times * TAU).sin() / times;
        let now = match self.kind {
            Tone(rough) => wave(1.0) + (wave(2.0) + wave(3.0)) * rough,
            Hiss | Swish => {
                let from = turns.floor();
                let [a, b] = [0, 1].map(|next| random(from as i64 + next, turn));
                let along = turns - from;
                a + (b - a) * along * along * (3.0 - 2.0 * along)
            }
        };
        now * fade * self.loud
    }
}

/// A number from -1 to 1 that is always the same for the same two.
fn random(at: i64, turn: u32) -> f64 {
    let mut mix = (at as u64 ^ u64::from(turn) << 40).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    mix = (mix ^ mix >> 31).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    (mix >> 11) as f64 / (1u64 << 52) as f64 - 1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_is_heard_ends_and_doesnt_click() {
        for (event, turn) in PlayEvent::ALL
            .into_iter()
            .filter(|event| *event != PlayEvent::Talked)
            .flat_map(|e| (0..5).map(move |t| (e, t)))
        {
            let all = (0..).map_while(|n| at(event, turn, f64::from(n) / 48_000.0));
            let all: Vec<f32> = all.collect();
            assert!(
                (0.1..2.0).contains(&(all.len() as f32 / 48_000.0)),
                "{event:?}"
            );
            let loud = all.iter().fold(0.0f32, |most, s| most.max(s.abs()));
            assert!((0.1..0.7).contains(&loud), "{event:?}: {loud}");
            assert!(all[0].abs() < 1e-3 && all[all.len() - 1].abs() < 1e-3);
            let jump = all.windows(2).map(|s| (s[1] - s[0]).abs());
            assert!(jump.fold(0.0, f32::max) < 0.1, "{event:?}");
        }
    }

    #[test]
    fn the_end_of_a_talk_is_quiet() {
        assert_eq!(at(PlayEvent::Talked, 0, 0.0), None);
    }

    #[test]
    fn no_two_steps_are_alike() {
        let step = |turn| at(PlayEvent::Stepped, turn, 0.01).unwrap();
        assert!((step(1) - step(2)).abs() > 1e-4);
        let coin = |turn| at(PlayEvent::Coin, turn, 0.01).unwrap();
        assert_eq!(coin(1), coin(2));
    }
}
