//! What a mouth does while someone speaks, from a recording or only from the words.

use crate::sound::Sound;

/// How many mouths there are for each second.
const RATE: f32 = 60.0;
/// A mouth is on its way to a sound before that is heard.
const AHEAD: f32 = 0.03;
/// Mouths to each side that one is mixed with, since lips don't jump.
const SOFT: usize = 3;
/// The longest recording that is listened to, in seconds.
const LONGEST: f32 = 300.0;

/// How a mouth is, each from 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Mouth {
    pub open: f32,
    /// The lips are ahead and close to each other, as in "you".
    pub round: f32,
    /// They are drawn apart to the sides, as in "see".
    pub wide: f32,
}

const fn mouth(open: f32, round: f32, wide: f32) -> Mouth {
    Mouth { open, round, wide }
}

impl Mouth {
    pub fn mix(self, to: Self, along: f32) -> Self {
        let mix = |from: f32, to: f32| from + (to - from) * along;
        Self {
            open: mix(self.open, to.open),
            round: mix(self.round, to.round),
            wide: mix(self.wide, to.wide),
        }
    }
}

/// All that a mouth does in one line.
#[derive(Clone, Debug, Default)]
pub(crate) struct Speech {
    mouths: Vec<Mouth>,
}

/// What a letter sounds like, more or less, and for how many seconds. Those that aren't said
/// have none.
fn letter(c: char) -> Option<(Mouth, f32)> {
    let c = c.to_lowercase().next().unwrap_or(c);
    Some(match c {
        'a' | 'á' | 'à' | 'â' | 'ä' | 'å' => (mouth(0.95, 0.0, 0.15), 0.10),
        'e' | 'é' | 'è' | 'ê' => (mouth(0.55, 0.0, 0.55), 0.09),
        'i' | 'y' | 'í' => (mouth(0.35, 0.0, 0.75), 0.09),
        'o' | 'ó' | 'ô' | 'ö' => (mouth(0.70, 0.65, 0.0), 0.10),
        'u' | 'w' | 'ú' | 'ü' => (mouth(0.30, 1.0, 0.0), 0.08),
        // Both lips meet.
        'm' | 'b' | 'p' => (mouth(0.0, 0.05, 0.0), 0.07),
        'f' | 'v' => (mouth(0.08, 0.0, 0.25), 0.06),
        's' | 'z' | 'c' | 'x' | 'ß' | 'ç' => (mouth(0.12, 0.0, 0.55), 0.06),
        'r' => (mouth(0.25, 0.4, 0.0), 0.05),
        'l' | 'd' | 't' | 'n' | 'ñ' => (mouth(0.25, 0.0, 0.15), 0.05),
        'k' | 'g' | 'h' | 'q' | 'j' => (mouth(0.30, 0.0, 0.10), 0.05),
        ' ' | '-' => (mouth(0.12, 0.0, 0.0), 0.03),
        ',' | ';' | ':' | '、' | '，' | '–' | '—' => (Mouth::default(), 0.22),
        '.' | '!' | '?' | '…' | '\n' | '。' | '！' | '？' => (Mouth::default(), 0.38),
        // A number is a word, and so is a letter of many other scripts.
        c if c.is_alphanumeric() => {
            let vowels = ['a', 'i', 'u', 'e', 'o'];
            (letter(vowels[c as usize % vowels.len()])?.0, 0.15)
        }
        _ => return None,
    })
}

impl Speech {
    /// Someone who says `words` as fast as people do. It is by how they are written, so a
    /// recording is better.
    pub fn of_words(words: &str) -> Self {
        let mut mouths = Vec::new();
        let mut last = None;
        let mut end = 0.0;
        for c in words.trim().chars() {
            // Two of the same are one sound, and three dots are one pause.
            if last == Some(c) {
                continue;
            }
            last = Some(c);
            if let Some((mouth, seconds)) = letter(c) {
                end += seconds;
                mouths.resize((end * RATE) as usize, mouth);
            }
        }
        Self { mouths }.softened()
    }

    /// What a mouth does for this to be heard, from how loud and how bright it is.
    pub fn of_sound(sound: &Sound) -> Self {
        let (rate, samples) = sound.mono(LONGEST);
        let each = rate / RATE;
        // Voices are much quieter further up, where vowels differ.
        let keeps = (-std::f32::consts::TAU * 270.0 / rate).exp();
        let mut last = 0.0;
        let mut filters = [450.0, 1700.0, 3500.0].map(|hertz| LowPass::new(hertz, rate));
        // How much there is of all of it, and then up to each of those and above.
        let mut parts: Vec<[f32; 5]> = Vec::new();
        for (at, sample) in samples.enumerate() {
            let place = (at as f32 / each) as usize;
            if place >= parts.len() {
                parts.push([0.0; 5]);
            }
            let bright = sample - last * keeps;
            last = sample;
            let below = filters.each_mut().map(|filter| filter.next(bright));
            let now = [sample, below[0], below[1], below[2], bright];
            for (all, now) in parts[place].iter_mut().zip(now) {
                *all += now * now / each;
            }
        }
        // A hiss is quiet, but not in the bright part of it.
        let loud = |part: &[f32; 5]| part[0].sqrt() + 2.0 * part[4].sqrt();
        let mut louds: Vec<f32> = parts.iter().map(loud).collect();
        louds.sort_by(f32::total_cmp);
        // Some recordings are quiet, but one with nothing in it isn't a voice.
        let most = louds.get(louds.len() * 9 / 10).copied().unwrap_or(0.0);
        let most = most.max(0.01);
        let mouths = parts.iter().map(|part| {
            let much = ((loud(part) / most - 0.06) / 0.7).clamp(0.0, 1.0);
            let all = part[4].max(1e-12);
            let between = |low: f32, high: f32| (high - low).max(0.0) / all;
            let middle = between(part[1], part[2]);
            let bright = between(part[2], part[3]);
            let hiss = between(part[3], part[4]);
            let ramp =
                |value: f32, from: f32, to: f32| ((value - from) / (to - from)).clamp(0.0, 1.0);
            // With closed lips, as in "m", there is only what is low.
            let open = ramp(middle, 0.04, 0.4);
            let wide = ramp(bright, 0.02, 0.09) * (1.0 - 0.6 * open);
            let is_dark = 1.0 - ramp(bright, 0.005, 0.05);
            let round = is_dark * ramp(middle, 0.08, 0.16) * (1.0 - ramp(middle, 0.25, 0.45));
            let teeth = ramp(hiss, 0.35, 0.65);
            let mouth = mouth(open.max(wide * 0.35), round, wide).mix(mouth(0.12, 0.0, 0.6), teeth);
            Mouth::default().mix(mouth, much)
        });
        Self {
            mouths: mouths.collect(),
        }
        .softened()
    }

    fn softened(self) -> Self {
        let count = self.mouths.len();
        let soft = |at: usize| {
            let mut sum = Mouth::default();
            let mut all = 0.0;
            for near in at.saturating_sub(SOFT)..=at + SOFT {
                let share = (SOFT + 1 - near.abs_diff(at)) as f32;
                all += share;
                // Before and after it, a mouth is closed.
                let one = self.mouths.get(near).copied().unwrap_or_default();
                sum = sum.mix(one, share / all);
            }
            sum
        };
        Self {
            mouths: (0..count).map(soft).collect(),
        }
    }

    /// How long it takes.
    pub fn seconds(&self) -> f32 {
        self.mouths.len() as f32 / RATE
    }

    /// How the mouth is so many seconds after it began. It is closed once that is over.
    pub fn at(&self, seconds: f32) -> Mouth {
        let at = (seconds + AHEAD).max(0.0) * RATE;
        let mouth = |at: usize| self.mouths.get(at).copied().unwrap_or_default();
        mouth(at as usize).mix(mouth(at as usize + 1), at.fract())
    }
}

/// Leaves only what is below a pitch.
#[derive(Clone, Copy)]
struct LowPass {
    /// How much of this sample and the two before it, and of what came out before.
    of: [f32; 3],
    out: [f32; 2],
    kept: [f32; 2],
}

impl LowPass {
    fn new(hertz: f32, rate: f32) -> Self {
        // A recording may have nothing that high.
        let turn = std::f32::consts::TAU * (hertz / rate).min(0.45);
        let (sin, cos) = turn.sin_cos();
        let round = sin * std::f32::consts::FRAC_1_SQRT_2;
        let all = 1.0 + round;
        let much = (1.0 - cos) / all;
        Self {
            of: [much * 0.5, much, much * 0.5],
            out: [-2.0 * cos / all, (1.0 - round) / all],
            kept: [0.0; 2],
        }
    }

    fn next(&mut self, sample: f32) -> f32 {
        let now = self.of[0] * sample + self.kept[0];
        self.kept[0] = self.of[1] * sample - self.out[0] * now + self.kept[1];
        self.kept[1] = self.of[2] * sample - self.out[1] * now;
        now
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// How the mouth is in the middle of what is said.
    fn said(words: &str) -> Mouth {
        let speech = Speech::of_words(words);
        speech.at(speech.seconds() * 0.5 - AHEAD)
    }

    /// A sound file with these in it.
    pub fn wav(rate: u32, samples: impl Iterator<Item = f32>) -> Vec<u8> {
        let data: Vec<u8> = samples
            .flat_map(|sample| ((sample * 32_000.0) as i16).to_le_bytes())
            .collect();
        let mut file = b"RIFF".to_vec();
        file.extend((36 + data.len() as u32).to_le_bytes());
        file.extend(b"WAVEfmt ");
        file.extend(16_u32.to_le_bytes());
        file.extend([1_u16, 1].map(u16::to_le_bytes).concat());
        file.extend([rate, rate * 2].map(u32::to_le_bytes).concat());
        file.extend([2_u16, 16].map(u16::to_le_bytes).concat());
        file.extend(b"data");
        file.extend((data.len() as u32).to_le_bytes());
        file.extend(data);
        file
    }

    /// Several tones at once, each with how loud it is, with silence before and after.
    fn sung(tones: &[(f32, f32)]) -> Speech {
        let rate = 16_000;
        let sample = |at: u32| {
            let time = at as f32 / rate as f32;
            let tone =
                |(hertz, loud): &(f32, f32)| (time * hertz * std::f32::consts::TAU).sin() * loud;
            let on = (0.5..1.5).contains(&time);
            f32::from(u8::from(on)) * tones.iter().map(tone).sum::<f32>()
        };
        Speech::of_sound(&Sound::read(wav(rate, (0..rate * 2).map(sample))).unwrap())
    }

    #[test]
    fn letters_look_like_what_they_sound_like() {
        let [ah, you, see, me] = ["aha", "uwu", "isi", "mbm"].map(said);
        assert!(ah.open > 0.4 && ah.open > you.open, "{ah:?} {you:?}");
        assert!(you.round > 0.7 && see.round < 0.1, "{you:?} {see:?}");
        assert!(see.wide > 0.4 && you.wide < 0.1);
        assert!(me.open < 0.05, "{me:?}");
    }

    #[test]
    fn it_takes_as_long_as_people_do_and_ends_with_the_mouth_closed() {
        let words = "I told you not to come here alone, and here you are.";
        let speech = Speech::of_words(words);
        assert!(
            (2.4..4.5).contains(&speech.seconds()),
            "{}",
            speech.seconds()
        );
        assert_eq!(speech.at(speech.seconds() + 0.1), Mouth::default());
        // Between two sentences it is closed too.
        let two = Speech::of_words("No. No.");
        let shut = (0..60).filter(|n| two.at(two.seconds() * *n as f32 / 60.0).open < 0.02);
        assert!(shut.count() > 20);
        assert_eq!(Speech::of_words("").seconds(), 0.0);
        assert!(Speech::of_words("東京の夜").seconds() > 0.4);
        assert!(
            Speech::of_words("Wait......").seconds() < Speech::of_words("Wait. Now.").seconds()
        );
    }

    #[test]
    fn a_recording_opens_and_shapes_the_mouth() {
        // Where the voice of someone is loudest when they say each of these.
        let ah = sung(&[(150.0, 0.3), (750.0, 0.25), (1100.0, 0.12)]);
        let see = sung(&[(280.0, 0.5), (2500.0, 0.03)]);
        let you = sung(&[(300.0, 0.5), (900.0, 0.08)]);
        let hiss = sung(&[(6500.0, 0.1)]);
        let hum = sung(&[(250.0, 0.5)]);
        for speech in [&ah, &see, &you, &hiss, &hum] {
            assert!(speech.at(0.2).open < 0.02 && speech.at(1.8).open < 0.02);
        }
        let [ah, see, you, hiss, hum] = [ah, see, you, hiss, hum].map(|speech| speech.at(1.0));
        assert!(ah.open > 0.6 && ah.open > you.open + 0.2, "{ah:?} {you:?}");
        assert!(see.wide > 0.4 && see.wide > ah.wide + 0.1, "{see:?} {ah:?}");
        assert!(you.round > 0.4 && you.round > see.round + 0.3, "{you:?}");
        assert!(hiss.open < 0.25 && hiss.wide > 0.4, "{hiss:?}");
        assert!(
            hum.open < 0.15 && hum.round < 0.2,
            "the lips are closed: {hum:?}"
        );
    }
}
