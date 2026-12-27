//! The short sounds of a game, made as they are played.

use std::f64::consts::TAU;

use rndr_motion::PlayEvent;

/// A tone that goes from one pitch to another while it fades.
struct Tone {
    /// When it starts and how long it is, in seconds.
    start: f64,
    length: f64,
    /// In hertz.
    from: f64,
    to: f64,
    loud: f64,
    /// How much of its overtones there is. None is round, and more is rough.
    rough: f64,
}

const fn tone(start: f64, length: f64, [from, to]: [f64; 2], loud: f64, rough: f64) -> Tone {
    Tone {
        start,
        length,
        from,
        to,
        loud,
        rough,
    }
}

const COIN: &[Tone] = &[
    tone(0.0, 0.1, [988.0; 2], 0.16, 0.2),
    tone(0.07, 0.4, [1319.0; 2], 0.2, 0.2),
];
const HURT: &[Tone] = &[
    tone(0.0, 0.35, [340.0, 90.0], 0.24, 0.6),
    tone(0.0, 0.12, [150.0, 60.0], 0.26, 0.4),
];
const JUMP: &[Tone] = &[tone(0.0, 0.18, [260.0, 560.0], 0.16, 0.1)];
const CHECKPOINT: &[Tone] = &[
    tone(0.0, 0.2, [587.0; 2], 0.16, 0.2),
    tone(0.12, 0.45, [880.0; 2], 0.18, 0.2),
];
const DOOR: &[Tone] = &[tone(0.0, 0.9, [130.0, 65.0], 0.3, 0.7)];
const WIN: &[Tone] = &[
    tone(0.0, 0.3, [523.0; 2], 0.18, 0.3),
    tone(0.13, 0.3, [659.0; 2], 0.18, 0.3),
    tone(0.26, 0.3, [784.0; 2], 0.18, 0.3),
    tone(0.39, 1.0, [1047.0; 2], 0.2, 0.3),
    tone(0.39, 1.0, [659.0; 2], 0.12, 0.3),
];
const LOSE: &[Tone] = &[
    tone(0.0, 0.4, [392.0; 2], 0.2, 0.3),
    tone(0.25, 0.4, [311.0; 2], 0.2, 0.3),
    tone(0.5, 1.1, [262.0, 247.0], 0.24, 0.4),
];

// Through the air, on something, and down.
const PUNCH: &[Tone] = &[tone(0.0, 0.13, [420.0, 170.0], 0.13, 0.1)];
const STRIKE: &[Tone] = &[
    tone(0.0, 0.14, [210.0, 70.0], 0.34, 0.5),
    tone(0.0, 0.06, [900.0, 300.0], 0.12, 0.6),
];
const BEAT: &[Tone] = &[
    tone(0.0, 0.3, [240.0, 50.0], 0.36, 0.5),
    tone(0.08, 0.45, [520.0, 130.0], 0.16, 0.3),
];
const NOTICE: &[Tone] = &[
    tone(0.0, 0.09, [440.0; 2], 0.13, 0.4),
    tone(0.09, 0.2, [659.0; 2], 0.15, 0.4),
];

/// What `event` sounds like `seconds` after it, or nothing when that is over.
pub fn at(event: PlayEvent, seconds: f64) -> Option<f32> {
    let tones = match event {
        PlayEvent::Coin => COIN,
        PlayEvent::Hurt => HURT,
        PlayEvent::Jumped => JUMP,
        PlayEvent::Checkpoint => CHECKPOINT,
        PlayEvent::Door => DOOR,
        PlayEvent::Won => WIN,
        PlayEvent::Lost => LOSE,
        PlayEvent::Punched => PUNCH,
        PlayEvent::Struck => STRIKE,
        PlayEvent::Beaten => BEAT,
        PlayEvent::Noticed => NOTICE,
        PlayEvent::Landed => &[],
    };
    let end = tones.iter().map(|t| t.start + t.length).fold(0.0, f64::max);
    let heard = tones.iter().map(|tone| tone.at(seconds - tone.start));
    (seconds < end).then(|| heard.sum::<f64>() as f32)
}

impl Tone {
    fn at(&self, seconds: f64) -> f64 {
        if !(0.0..self.length).contains(&seconds) {
            return 0.0;
        }
        let along = seconds / self.length;
        // Coming in at once, or stopping before it is silent, would click.
        let fade = (seconds / 0.004).min(1.0) * (1.0 - along).powi(2);
        let turns = (self.from + (self.to - self.from) * along / 2.0) * seconds;
        let wave = |times: f64| (turns * times * TAU).sin() / times;
        let over = wave(2.0) + wave(3.0);
        (wave(1.0) + over * self.rough) * fade * self.loud
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_is_heard_ends_and_doesnt_click() {
        for event in [
            PlayEvent::Coin,
            PlayEvent::Hurt,
            PlayEvent::Jumped,
            PlayEvent::Checkpoint,
            PlayEvent::Door,
            PlayEvent::Won,
            PlayEvent::Lost,
            PlayEvent::Punched,
            PlayEvent::Struck,
            PlayEvent::Beaten,
            PlayEvent::Noticed,
        ] {
            let all = (0..).map_while(|n| at(event, f64::from(n) / 48_000.0));
            let all: Vec<f32> = all.collect();
            assert!((0.1..2.0).contains(&(all.len() as f32 / 48_000.0)));
            let loud = all.iter().fold(0.0f32, |most, s| most.max(s.abs()));
            assert!((0.1..0.6).contains(&loud), "{event:?}: {loud}");
            assert!(all[0].abs() < 1e-3 && all[all.len() - 1].abs() < 1e-3);
            let jump = all.windows(2).map(|s| (s[1] - s[0]).abs());
            assert!(jump.fold(0.0, f32::max) < 0.1, "{event:?}");
        }
        assert_eq!(at(PlayEvent::Landed, 0.0), None);
    }
}
