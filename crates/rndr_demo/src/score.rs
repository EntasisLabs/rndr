//! Makes the music and the noises, one wave at a time.

use std::f32::consts::TAU;

use crate::making::{chance, mix, smooth};

/// Samples in a second.
pub(crate) const RATE: usize = 48_000;
/// How loud the loudest moment ends up.
const PEAK: f32 = 0.82;

/// The sound of a film, in stereo.
pub struct Score {
    dry: Vec<[f32; 2]>,
    /// What goes to the room as well, which gives it back later.
    wet: Vec<[f32; 2]>,
}

/// The pitch of a key of a piano, where 69 is the A at 440 Hz.
pub fn key(number: f32) -> f32 {
    440.0 * 2f32.powf((number - 69.0) / 12.0)
}

/// The two sides of something at `pan`, from −1 for the left to 1.
fn sides(pan: f32) -> [f32; 2] {
    let (right, left) = ((pan.clamp(-1.0, 1.0) + 1.0) * TAU / 8.0).sin_cos();
    [left, right]
}

/// Lets through what is below a pitch.
#[derive(Default)]
struct Dull(f32);

impl Dull {
    fn pass(&mut self, sample: f32, pitch: f32) -> f32 {
        self.0 += (sample - self.0) * (1.0 - (-TAU * pitch / RATE as f32).exp());
        self.0
    }
}

impl Score {
    /// Silence.
    pub fn new(seconds: f32) -> Self {
        let silence = vec![[0.0; 2]; (seconds * RATE as f32) as usize];
        Self {
            dry: silence.clone(),
            wet: silence,
        }
    }

    /// How long it is.
    pub fn seconds(&self) -> f32 {
        self.dry.len() as f32 / RATE as f32
    }

    /// Add what `wave` gives for each moment after `at`. `room` is the share of it that
    /// the room gives back.
    pub(crate) fn add(
        &mut self,
        at: f32,
        long: f32,
        pan: f32,
        room: f32,
        mut wave: impl FnMut(f32) -> f32,
    ) {
        let from = (at.max(0.0) * RATE as f32) as usize;
        let to = (((at + long) * RATE as f32) as usize).min(self.dry.len());
        let sides = sides(pan);
        for sample in from..to {
            let value = wave((sample - from) as f32 / RATE as f32);
            for side in 0..2 {
                self.dry[sample][side] += value * sides[side];
                self.wet[sample][side] += value * sides[side] * room;
            }
        }
    }

    /// Strings and air: a chord that swells and goes.
    pub(crate) fn pad(&mut self, keys: &[f32], at: f32, long: f32, loud: f32, bright: f32) {
        for (voice, number) in keys.iter().enumerate() {
            for twin in 0..3 {
                let seed = (voice * 7 + twin) as u32;
                let pitch = key(*number) * (1.0 + (twin as f32 - 1.0) * 0.0035);
                let start = chance(seed);
                let mut dull = Dull::default();
                let pan = (twin as f32 - 1.0) * 0.8;
                self.add(at, long, pan, 0.7, |t| {
                    let swell = smooth(0.0, long * 0.4, t) * (1.0 - smooth(long * 0.6, long, t));
                    let turn = (t * pitch + start).fract();
                    let saw = 2.0 * turn - 1.0;
                    let breath = 1.0 + 0.25 * (t * 0.7 + start * TAU).sin();
                    let open = pitch * mix(1.2, 7.0, bright * swell) * breath;
                    dull.pass(saw, open) * swell * loud * 0.16
                });
            }
        }
    }

    /// Something small and clear that is struck.
    pub(crate) fn bell(&mut self, number: f32, at: f32, loud: f32, pan: f32) {
        let pitch = key(number);
        self.add(at, 5.0, pan, 1.0, |t| {
            let partial = |times: f32, share: f32, gone: f32| {
                (t * pitch * times * TAU).sin() * share * (-t * gone).exp()
            };
            let struck = smooth(0.0, 0.004, t);
            (partial(1.0, 1.0, 1.3)
                + partial(2.01, 0.42, 2.4)
                + partial(3.98, 0.2, 5.0)
                + partial(6.7, 0.08, 9.0))
                * struck
                * loud
                * 0.3
        });
    }

    /// Low piano-like strings, struck softly.
    pub(crate) fn pluck(&mut self, number: f32, at: f32, loud: f32, pan: f32) {
        let pitch = key(number);
        let mut dull = Dull::default();
        self.add(at, 4.0, pan, 0.6, |t| {
            let mut sum = 0.0;
            for partial in 1..=7 {
                let times = partial as f32;
                let strange = times * (1.0 + 0.0004 * times * times);
                sum +=
                    (t * pitch * strange * TAU).sin() / times * (-t * (0.7 + times * 0.55)).exp();
            }
            dull.pass(sum, pitch * 6.0) * smooth(0.0, 0.006, t) * loud * 0.42
        });
    }

    /// Deep, and felt more than heard.
    pub(crate) fn drum(&mut self, at: f32, loud: f32) {
        let mut turn = 0.0;
        self.add(at, 1.8, 0.0, 0.5, |t| {
            turn += (38.0 + 70.0 * (-t * 26.0).exp()) / RATE as f32;
            (turn * TAU).sin() * (-t * 3.4).exp() * smooth(0.0, 0.003, t) * loud
        });
    }

    /// Wind, rain or the sea: noise below `high` and above `low`, as loud as `loud`
    /// says at each moment.
    pub(crate) fn noise(
        &mut self,
        [low, high]: [f32; 2],
        pan: f32,
        seed: u32,
        loud: impl Fn(f32) -> f32,
    ) {
        let (mut top, mut under) = (Dull::default(), Dull::default());
        let mut bits = seed.wrapping_mul(747_796_405) | 1;
        let long = self.seconds();
        self.add(0.0, long, pan, 0.2, |t| {
            bits ^= bits << 13;
            bits ^= bits >> 17;
            bits ^= bits << 5;
            let white = bits as f32 / u32::MAX as f32 * 2.0 - 1.0;
            let below = top.pass(white, high);
            (below - under.pass(below, low)) * loud(t)
        });
    }

    /// A short dry click, such as that of a watch.
    pub(crate) fn tick(&mut self, at: f32, pitch: f32, loud: f32, pan: f32) {
        self.add(at, 0.06, pan, 0.35, |t| {
            let ring = (t * pitch * TAU).sin() + 0.6 * (t * pitch * 2.76 * TAU).sin();
            ring * (-t * 160.0).exp() * loud
        });
    }

    /// The finished sound: with its room, and as loud as it should be.
    pub(crate) fn finish(mut self) -> Vec<[f32; 2]> {
        let room = room(&self.wet);
        for (dry, wet) in self.dry.iter_mut().zip(room) {
            for side in 0..2 {
                dry[side] += wet[side];
            }
        }
        let samples = self.dry.len();
        // Without the few loudest, or one drum would make all else quiet.
        let mut heights: Vec<f32> = self
            .dry
            .iter()
            .map(|s| s[0].abs().max(s[1].abs()))
            .collect();
        let most = samples - 1 - samples / 2000;
        let (_, high, _) = heights.select_nth_unstable_by(most, f32::total_cmp);
        let times = PEAK / high.max(1e-3);
        let edge = RATE as f32 * 1.5;
        for (at, sample) in self.dry.iter_mut().enumerate() {
            let end = smooth(0.0, edge * 0.2, at as f32) * smooth(0.0, edge, (samples - at) as f32);
            for side in sample {
                // Bends what is still too loud.
                *side = (*side * times).tanh() * end;
            }
        }
        self.dry
    }
}

/// What a large room gives back.
fn room(dry: &[[f32; 2]]) -> Vec<[f32; 2]> {
    // Not multiples of each other, so that no echo stands out.
    const WALLS: [usize; 6] = [1931, 2311, 2741, 3203, 3761, 4327];
    let mut walls: Vec<Vec<f32>> = WALLS.iter().map(|long| vec![0.0; *long]).collect();
    let mut dull = [const { Dull(0.0) }; 6];
    let mut out = Vec::with_capacity(dry.len());
    for (at, [left, right]) in dry.iter().enumerate() {
        let back: [f32; 6] = std::array::from_fn(|wall| walls[wall][at % WALLS[wall]]);
        // Each wall sends what it got to all of the others.
        let all = back.iter().sum::<f32>() / 3.0;
        for (wall, line) in walls.iter_mut().enumerate() {
            let into = if wall % 2 == 0 { *left } else { *right };
            let sent = dull[wall].pass((back[wall] - all) * 0.86, 4200.0);
            line[at % WALLS[wall]] = into * 0.4 + sent;
        }
        out.push([
            (back[0] - back[2] + back[4]) * 0.55,
            (back[1] - back[3] + back[5]) * 0.55,
        ]);
    }
    out
}

/// `samples` as a WAV file.
pub(crate) fn wav(samples: &[[f32; 2]]) -> Vec<u8> {
    let bytes = samples.len() as u32 * 4;
    let mut file = Vec::with_capacity(44 + bytes as usize);
    file.extend(b"RIFF");
    file.extend((36 + bytes).to_le_bytes());
    file.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    file.extend((RATE as u32).to_le_bytes());
    file.extend((RATE as u32 * 4).to_le_bytes());
    file.extend(b"\x04\0\x10\0data");
    file.extend(bytes.to_le_bytes());
    for side in samples.iter().flatten() {
        file.extend(((side.clamp(-1.0, 1.0) * 32_767.0) as i16).to_le_bytes());
    }
    file
}
