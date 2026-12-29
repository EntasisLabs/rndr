//! Plays the sound in time with the picture.
//!
//! There is one [`Clock`], and both go by it. It starts at the moment the first
//! of the sound is heard, which is a little after a device gets it, and the
//! picture waits for that. From then on it is real time: a picture that takes
//! long to draw is skipped, and the sound never waits for it. A device whose own
//! idea of a second is a little off is put right when it is [`SLIP`] away.
//!
//! Without a device there is no clock, and the picture plays as it does without
//! a sound.
//!
//! In a game it is the other way round. That goes on by itself, the sound follows
//! it, and the [`effects`] are mixed in.

use std::any::Any;
use std::sync::{Arc, Mutex, MutexGuard};
#[cfg(feature = "editor")]
use std::time::Duration;

use rndr_motion::{Cue, Happening, Moment, Play, PlayEvent, Sound, SoundTrack};
// A browser has no other.
use web_time::Instant;

use crate::effects;

#[cfg(feature = "editor")]
/// How long the picture waits for the sound. After that the sound joins in when
/// it can, at the right place.
const PATIENCE: Duration = Duration::from_secs(1);
/// How many seconds the sound can be from the clock. Jumping can be heard, and
/// less than this can't be seen.
const SLIP: f64 = 0.05;
/// How far it can be from a game, which has a hard time saying exactly when it is.
const LAG: f64 = 0.12;
/// How many effects are heard at once.
const EFFECTS: usize = 16;
/// What is as loud as this or less isn't worth a place.
const FAINT: f32 = 0.03;
/// How many crates are heard bumping in one step.
const BUMPS: usize = 3;

/// What time of the video it is, in seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Clock {
    from: f64,
    /// When it was `from`. Nothing has been heard until there is one.
    since: Option<Instant>,
    /// Where it starts over.
    end: f64,
}

impl Clock {
    fn at(&self, now: Instant) -> f64 {
        let passed = self.since.map(|since| now.saturating_duration_since(since));
        (self.from + passed.unwrap_or_default().as_secs_f64()) % self.end
    }

    /// How far two times are from each other. Near the end, one can have started
    /// over when the other hasn't.
    fn apart(&self, a: f64, b: f64) -> f64 {
        let far = (a - b).abs();
        far.min(self.end - far)
    }
}

/// What is playing.
#[derive(Clone)]
struct Part {
    sound: Arc<Sound>,
    cue: Cue,
    clock: Clock,
}

impl Part {
    fn new(track: &SoundTrack, clock: Clock) -> Self {
        Self {
            sound: Arc::clone(track.sound()),
            cue: track.cue(),
            clock,
        }
    }
}

/// What is heard once.
#[derive(Clone)]
struct Effect {
    noise: Noise,
    /// For how many seconds already.
    at: f64,
    /// How loud it is on the left and on the right.
    sides: [f32; 2],
}

#[derive(Clone)]
enum Noise {
    /// Made as it is played, and a little different each turn.
    Made(PlayEvent, u32),
    Own(Arc<Sound>, Cue),
}

impl Effect {
    /// What it sounds like `later`, or nothing when it is over.
    fn after(&self, later: f64) -> Option<[f32; 2]> {
        let at = self.at + later;
        let both = match &self.noise {
            Noise::Made(event, turn) => [effects::at(*event, *turn, at)?; 2],
            Noise::Own(_, cue) if at >= f64::from(cue.length) => return None,
            Noise::Own(sound, cue) => sound.at(cue, at),
        };
        Some([both[0] * self.sides[0], both[1] * self.sides[1]])
    }

    /// The one that an application gave, or else the usual one.
    fn of(event: PlayEvent, own: Option<&SoundTrack>, turn: u32, sides: [f32; 2]) -> Self {
        let own = own.map(|track| Noise::Own(Arc::clone(track.sound()), track.cue()));
        Self {
            noise: own.unwrap_or(Noise::Made(event, turn)),
            at: 0.0,
            sides,
        }
    }
}

/// Music that goes on from its start when it is over, and where in it that is.
#[derive(Clone)]
struct Music {
    sound: Arc<Sound>,
    cue: Cue,
    at: f64,
}

/// Loud things at once get no louder than a speaker can be, and don't crackle.
fn soften(sample: f32) -> f32 {
    const KNEE: f32 = 0.7;
    let over = (sample.abs() - KNEE).max(0.0) / (1.0 - KNEE);
    sample.clamp(-KNEE, KNEE) + (1.0 - KNEE) * over.tanh().copysign(sample)
}

/// What the editor and the device's own thread share.
#[derive(Default)]
struct Desk {
    /// None is silence.
    part: Option<Part>,
    effects: [Option<Effect>; EFFECTS],
    music: Option<Music>,
    /// What someone says, and which line that is.
    line: Option<(u64, Effect)>,
    /// Why nothing can be heard.
    trouble: Option<String>,
}

impl Desk {
    fn add(&mut self, effect: Effect) {
        // The one that has been heard for longest makes room.
        let age = |effect: &Option<Effect>| effect.as_ref().map_or(f64::INFINITY, |e| e.at);
        let places = self.effects.iter_mut();
        if let Some(place) = places.max_by(|a, b| age(a).total_cmp(&age(b))) {
            *place = Some(effect);
        }
    }
}

type Shared = Arc<Mutex<Desk>>;

/// It is plain data, so a panic elsewhere can't leave it broken. Neither side
/// holds it for longer than it takes to copy a part.
fn open(desk: &Shared) -> MutexGuard<'_, Desk> {
    desk.lock().unwrap_or_else(|e| e.into_inner())
}

/// Where a device gets what it plays, on its own thread.
pub struct Mixer {
    desk: Shared,
    /// The time of the video that comes next.
    next: Option<f64>,
}

impl Mixer {
    /// Fill `out`, which has a sample for each channel in turn, with what is
    /// heard from `heard` on.
    pub fn fill(&mut self, out: &mut [f32], channels: usize, rate: u32, heard: Instant) {
        out.fill(0.0);
        let channels = channels.max(1);
        let step = 1.0 / f64::from(rate);
        let (part, effects, music, line) = {
            let mut desk = open(&self.desk);
            if let Some(part) = &mut desk.part {
                part.clock.since.get_or_insert(heard);
            }
            let effects = desk.effects.clone();
            let music = desk.music.clone();
            let passed = (out.len() / channels) as f64 * step;
            for place in &mut desk.effects {
                *place = place.take().filter(|effect| effect.after(passed).is_some());
                if let Some(effect) = place {
                    effect.at += passed;
                }
            }
            if let Some(music) = &mut desk.music {
                music.at = (music.at + passed) % f64::from(music.cue.length);
            }
            let line = desk.line.as_ref().map(|(_, line)| line.clone());
            if let Some((_, line)) = &mut desk.line {
                line.at += passed;
            }
            (desk.part.clone(), effects, music, line)
        };
        let mut at = part.as_ref().map(|Part { clock, .. }| {
            let due = clock.at(heard);
            let next = self.next.filter(|at| clock.apart(*at, due) < SLIP);
            next.unwrap_or(due)
        });
        for (n, sample) in out.chunks_exact_mut(channels).enumerate() {
            let passed = n as f64 * step;
            let mut both = [0.0; 2];
            let mut add = |[left, right]: [f32; 2]| {
                both[0] += left;
                both[1] += right;
            };
            let effects = effects.iter().flatten().chain(&line);
            effects
                .filter_map(|effect| effect.after(passed))
                .for_each(&mut add);
            if let Some(Music { sound, cue, at }) = &music {
                add(sound.at(cue, (at + passed) % f64::from(cue.length)));
            }
            if let (Some(Part { sound, cue, clock }), Some(at)) = (&part, &mut at) {
                add(sound.at(cue, *at));
                *at = (*at + step) % clock.end;
            }
            let [left, right] = both.map(soften);
            match sample {
                [one] => *one = (left + right) / 2.0,
                // Others, such as one behind, stay silent.
                [l, r, ..] => [*l, *r] = [left, right],
                [] => {}
            }
        }
        self.next = at;
    }

    /// Says why nothing can be heard, from anywhere.
    pub fn complaint(&self) -> impl Fn(String) + Send + 'static {
        let desk = Arc::clone(&self.desk);
        move |trouble| open(&desk).trouble = Some(trouble)
    }
}

/// Something that sound comes out of.
pub trait Device: Send {
    /// Ask `mixer` for sound from now on, until what this returns is dropped.
    /// Opening it can take a while, so that is done elsewhere.
    fn play(&mut self, mixer: Mixer) -> Box<dyn Any + Send>;

    /// The time that [`Mixer::fill`] counts in.
    fn now(&self) -> Instant {
        Instant::now()
    }
}

struct Playing {
    desk: Shared,
    #[cfg(feature = "editor")]
    asked: Instant,
    /// Keeps the device going.
    _stream: Box<dyn Any + Send>,
}

impl Playing {
    fn new(device: &mut dyn Device, part: Option<Part>) -> Self {
        let desk = Arc::new(Mutex::new(Desk {
            part,
            ..Desk::default()
        }));
        let mixer = Mixer {
            desk: Arc::clone(&desk),
            next: None,
        };
        Self {
            desk,
            #[cfg(feature = "editor")]
            asked: device.now(),
            _stream: device.play(mixer),
        }
    }
}

/// The editor's side.
#[derive(Default)]
pub struct Voice {
    /// Without one it is silent.
    device: Option<Box<dyn Device>>,
    playing: Option<Playing>,
    /// It didn't work, and isn't tried again before the next time.
    broken: bool,
    /// How many effects there have been.
    turn: u32,
    /// Where the music of a game goes on, after a pause.
    music: f64,
}

impl Voice {
    pub fn new(device: Box<dyn Device>) -> Self {
        Self {
            device: Some(device),
            ..Self::default()
        }
    }

    #[cfg(feature = "editor")]
    /// Play `track` from second `from`, starting over at `end`. When it plays
    /// already, that goes on from where it is, with what has changed.
    pub fn play(&mut self, track: Option<&SoundTrack>, from: f64, end: f64) {
        let (Some(device), Some(track)) = (&mut self.device, track) else {
            self.playing = None;
            return;
        };
        if self.broken {
            return;
        }
        if let Some(playing) = &self.playing {
            let now = device.now();
            let mut desk = open(&playing.desk);
            if let Some(clock) = desk.part.as_ref().map(|p| p.clock) {
                let clock = if clock.end == end {
                    clock
                } else {
                    Clock {
                        from: clock.at(now) % end,
                        since: clock.since.map(|since| since.max(now)),
                        end,
                    }
                };
                desk.part = Some(Part::new(track, clock));
            }
            return;
        }
        let clock = Clock {
            from: from % end,
            since: None,
            end,
        };
        let part = Part::new(track, clock);
        self.playing = Some(Playing::new(&mut **device, Some(part)));
    }

    /// After a step of `play`, have its sound go along, and make those of what
    /// happened in it. The first time, this opens the device.
    pub fn play_along(&mut self, play: &Play) {
        let Some(device) = self.device.as_mut().filter(|_| !self.broken) else {
            return;
        };
        let now = device.now();
        let [at, end] = play.playhead();
        let playing = self.playing.get_or_insert_with(|| {
            let clock = Clock {
                from: at,
                since: None,
                end,
            };
            let part = play.sound().map(|track| Part::new(track, clock));
            Playing::new(&mut **device, part)
        });
        let mut desk = open(&playing.desk);
        if let Some(Part { clock, .. }) = &mut desk.part {
            let heard = clock.since.is_some();
            // A slow device joins in where the game is by then, and so does it after
            // a stall, which the game leaves out.
            if !heard || clock.apart(clock.at(now), at) > LAG {
                clock.from = at;
                clock.since = heard.then_some(now);
            }
        }
        let music = play.sound_of(Moment::Music);
        if music.is_none() {
            desk.music = None;
        } else if desk.music.is_none() {
            desk.music = music.map(|track| Music {
                sound: Arc::clone(track.sound()),
                cue: track.cue(),
                at: self.music % f64::from(track.cue().length),
            });
        }
        self.music = desk.music.as_ref().map_or(0.0, |music| music.at);
        Self::make(play, &mut desk);
        Self::speak(play, &mut desk);
        let mut bumps = 0;
        for Happening {
            event, at, hard, ..
        } in play.happened().iter().copied()
        {
            bumps += usize::from(event == PlayEvent::Bumped);
            if event == PlayEvent::Bumped && bumps > BUMPS {
                continue;
            }
            let sides = match event {
                // These are for the player, and not from anywhere.
                PlayEvent::Won | PlayEvent::Lost | PlayEvent::Door | PlayEvent::Coin => [1.0; 2],
                _ => play.ears(at).map(|side| side * (0.2 + 0.8 * hard)),
            };
            if sides[0].max(sides[1]) > FAINT {
                self.turn = self.turn.wrapping_add(1);
                let own = play.sound_of(Moment::On(event));
                desk.add(Effect::of(event, own, self.turn, sides));
            }
        }
    }

    /// Have a line be heard for as long as it is said, and go along with the mouth.
    fn speak(play: &Play, desk: &mut Desk) {
        let spoken = play.spoken().filter(|_| play.question().is_none());
        let Some((spoken, track)) = spoken.and_then(|s| Some((s, s.voice?))) else {
            desk.line = None;
            return;
        };
        let at = f64::from(spoken.seconds);
        let goes_on = desk
            .line
            .as_ref()
            .is_some_and(|(number, line)| *number == spoken.number && (line.at - at).abs() < LAG);
        if !goes_on {
            let noise = Noise::Own(Arc::clone(track.sound()), track.cue());
            let sides = [1.0; 2];
            desk.line = Some((spoken.number, Effect { noise, at, sides }));
        }
    }

    /// What the rules made since the last step.
    fn make(play: &Play, desk: &mut Desk) {
        for (name, from) in play.made_sounds() {
            let Some(track) = play.sound_called(name) else {
                continue;
            };
            let sides = from.map_or([1.0; 2], |from| play.ears(from));
            if sides[0].max(sides[1]) > FAINT {
                desk.add(Effect {
                    noise: Noise::Own(Arc::clone(track.sound()), track.cue()),
                    at: 0.0,
                    sides,
                });
            }
        }
    }

    #[cfg(feature = "editor")]
    /// Let someone hear what a moment sounds like: `own`, or else the usual.
    pub fn hear(&mut self, moment: Moment, own: Option<&SoundTrack>) {
        let Some(device) = self.device.as_mut().filter(|_| !self.broken) else {
            return;
        };
        let effect = match (moment, own) {
            (Moment::On(event), own) => {
                self.turn = self.turn.wrapping_add(1);
                Effect::of(event, own, self.turn, [1.0; 2])
            }
            (Moment::Music, Some(track)) => Effect {
                noise: Noise::Own(Arc::clone(track.sound()), track.cue()),
                at: 0.0,
                sides: [1.0; 2],
            },
            (Moment::Music, None) => return,
        };
        let playing = self
            .playing
            .get_or_insert_with(|| Playing::new(&mut **device, None));
        open(&playing.desk).add(effect);
    }

    /// Be silent until the game goes on, and then have its music go on too.
    pub fn pause(&mut self) {
        let music = self.music;
        self.stop();
        self.music = music;
    }

    pub fn stop(&mut self) {
        // The device may still ask for a moment.
        if let Some(playing) = self.playing.take() {
            *open(&playing.desk) = Desk::default();
        }
        self.broken = false;
        self.music = 0.0;
    }

    #[cfg(feature = "editor")]
    /// The second of the video that is heard now, when there is a sound playing.
    pub fn at(&self) -> Option<f64> {
        let (device, playing) = (self.device.as_ref()?, self.playing.as_ref()?);
        let now = device.now();
        let mut desk = open(&playing.desk);
        let clock = &mut desk.part.as_mut()?.clock;
        if clock.since.is_none() && now.saturating_duration_since(playing.asked) > PATIENCE {
            clock.since = Some(now);
        }
        Some(clock.at(now))
    }

    #[cfg(feature = "editor")]
    /// What went wrong, once. It is silent from then on.
    pub fn trouble(&mut self) -> Option<String> {
        let trouble = open(&self.playing.as_ref()?.desk).trouble.take()?;
        self.playing = None;
        self.broken = true;
        Some(trouble)
    }
}

#[cfg(all(test, feature = "editor"))]
pub mod tests {
    use super::*;
    use crate::editor::{Act, Editor, Field};
    use crate::timeline::{Span, Timeline};
    use rndr_core::Color;
    use rndr_kit::{PointerButton, PointerEvent, PointerKind};
    use rndr_motion::glam::{Vec2, Vec3};
    use rndr_motion::{Controls, Edit, Line, Object, Project, Role};

    /// A device that plays only when time is let pass, and keeps what it played.
    #[derive(Clone)]
    pub struct Tape(Arc<Mutex<Reel>>);

    struct Reel {
        started: Instant,
        passed: Duration,
        /// How long from getting a sound to it being heard.
        late: Duration,
        mixer: Option<Mixer>,
        /// Whether what it is asked for is kept waiting.
        opening: bool,
        /// Real seconds since the start, and how loud it was.
        played: Vec<(f64, f32)>,
    }

    pub const RATE: u32 = 8000;

    impl Tape {
        pub fn new(late: Duration) -> Self {
            Self(Arc::new(Mutex::new(Reel {
                started: Instant::now(),
                passed: Duration::ZERO,
                late,
                mixer: None,
                opening: false,
                played: Vec::new(),
            })))
        }

        fn reel(&self) -> MutexGuard<'_, Reel> {
            self.0.lock().unwrap()
        }

        /// Let `time` pass, on a device that plays `fast` times as fast as it should.
        pub fn run(&self, time: Duration, fast: f64) {
            let reel = &mut *self.reel();
            let until = reel.passed + time;
            let part = Duration::from_millis(10);
            while reel.passed < until {
                let at = reel.passed + reel.late;
                let mut out = vec![0.0; (f64::from(RATE) * 0.01 * fast) as usize * 2];
                if let Some(mixer) = reel.mixer.as_mut().filter(|_| !reel.opening) {
                    mixer.fill(&mut out, 2, RATE, reel.started + at);
                }
                let step = 0.01 / (out.len() / 2) as f64;
                let samples = out.chunks(2).enumerate();
                reel.played
                    .extend(samples.map(|(n, s)| (at.as_secs_f64() + n as f64 * step, s[0])));
                reel.passed += part;
            }
        }

        pub fn open_slowly(&self, opening: bool) {
            self.reel().opening = opening;
        }

        pub fn fail(&self, why: &str) {
            (self.reel().mixer.as_ref().unwrap().complaint())(why.into());
        }

        /// When clicks were heard, in seconds since the start.
        pub fn clicks(&self) -> Vec<f64> {
            let mut all: Vec<f64> = Vec::new();
            for (at, loud) in &self.reel().played {
                if *loud > 0.1 && all.last().is_none_or(|last| at - last > 0.005) {
                    all.push(*at);
                }
            }
            all
        }

        pub fn is_playing(&self) -> bool {
            self.reel().mixer.is_some()
        }
    }

    struct Eject(Tape);

    impl Drop for Eject {
        fn drop(&mut self) {
            self.0.reel().mixer = None;
        }
    }

    impl Device for Tape {
        fn play(&mut self, mixer: Mixer) -> Box<dyn Any + Send> {
            self.reel().mixer = Some(mixer);
            Box::new(Eject(self.clone()))
        }
        fn now(&self) -> Instant {
            let reel = self.reel();
            reel.started + reel.passed
        }
    }

    /// A WAV file with a click at each of `clicks`, in seconds.
    pub fn wav(seconds: f64, clicks: &[f64]) -> Vec<u8> {
        let count = (seconds * f64::from(RATE)) as u32;
        let mut file = b"RIFF".to_vec();
        file.extend((36 + count * 2).to_le_bytes());
        file.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        file.extend(RATE.to_le_bytes());
        file.extend((RATE * 2).to_le_bytes());
        file.extend(b"\x02\0\x10\0data");
        file.extend((count * 2).to_le_bytes());
        for n in 0..count {
            let at = f64::from(n) / f64::from(RATE);
            let on = clicks.iter().any(|c| (0.0..0.002).contains(&(at - c)));
            file.extend(if on { 16000_i16 } else { 0 }.to_le_bytes());
        }
        file
    }

    fn track(clicks: &[f64], start: f32) -> SoundTrack {
        let sound = Arc::new(Sound::read(wav(4.0, clicks)).unwrap());
        let mut project = Project::default();
        let name = "Clicks".into();
        project.edit(Edit::AddSound { name, sound, start }).unwrap();
        project.document().sound().unwrap().clone()
    }

    fn near(found: &[f64], wanted: &[f64]) {
        let same = found.len() == wanted.len();
        let near = found.iter().zip(wanted).all(|(a, b)| (a - b).abs() < 0.002);
        assert!(same && near, "{found:?} and not {wanted:?}");
    }

    const LATE: Duration = Duration::from_millis(80);

    #[test]
    fn the_picture_waits_for_a_slow_device_and_then_they_agree() {
        let tape = Tape::new(LATE);
        let mut voice = Voice::new(Box::new(tape.clone()));
        tape.open_slowly(true);
        voice.play(Some(&track(&[0.0, 1.0], 0.0)), 0.0, 4.0);
        tape.run(Duration::from_millis(300), 1.0);
        assert_eq!(voice.at(), Some(0.0), "nothing is heard yet");
        tape.open_slowly(false);
        tape.run(Duration::from_millis(1100), 1.0);
        // The first is heard 80 ms after it got through, and nothing is cut off.
        near(&tape.clicks(), &[0.38, 1.38]);
        // After 1.4 seconds, it has been going for 1.02 of them.
        assert!((voice.at().unwrap() - 1.02).abs() < 1e-6);
        voice.stop();
        assert!(!tape.is_playing() && voice.at().is_none());
    }

    #[test]
    fn a_device_that_never_starts_holds_nothing_up() {
        let tape = Tape::new(LATE);
        let mut voice = Voice::new(Box::new(tape.clone()));
        tape.open_slowly(true);
        let track = track(&[2.0], 0.0);
        voice.play(Some(&track), 0.0, 4.0);
        tape.run(Duration::from_millis(1010), 1.0);
        assert_eq!(voice.at(), Some(0.0));
        tape.run(Duration::from_millis(500), 1.0);
        assert!((voice.at().unwrap() - 0.5).abs() < 1e-6);
        // When it does, it joins in at the right place.
        tape.open_slowly(false);
        tape.run(Duration::from_millis(2000), 1.0);
        near(&tape.clicks(), &[3.01]);

        tape.fail("it is gone");
        assert_eq!(voice.trouble().as_deref(), Some("it is gone"));
        voice.play(Some(&track), 0.0, 4.0);
        assert!(!tape.is_playing() && voice.at().is_none(), "not again");
        voice.stop();
        voice.play(Some(&track), 0.0, 4.0);
        assert!(tape.is_playing(), "until it is asked for again");
    }

    #[test]
    fn it_starts_over_with_the_picture_and_changes_while_it_plays() {
        let tape = Tape::new(Duration::ZERO);
        let mut voice = Voice::new(Box::new(tape.clone()));
        let clicks = track(&[0.5], 0.0);
        // The video is a second long, and the sound longer.
        voice.play(Some(&clicks), 0.75, 1.0);
        tape.run(Duration::from_secs(2), 1.0);
        near(&tape.clicks(), &[0.75, 1.75]);
        assert!((voice.at().unwrap() - 0.75).abs() < 1e-6);
        // It is moved, and then turned off, at 2 seconds.
        voice.play(Some(&track(&[0.5], 0.25)), 0.0, 1.0);
        tape.run(Duration::from_secs(1), 1.0);
        near(&tape.clicks()[2..], &[2.0]);
        // The video gets longer, and the time stays what it is.
        voice.play(Some(&clicks), 0.0, 3.0);
        assert!((voice.at().unwrap() - 0.75).abs() < 1e-6);
        tape.run(Duration::from_secs(3), 1.0);
        near(&tape.clicks()[3..], &[5.75]);
        voice.play(None, 0.0, 3.0);
        assert!(!tape.is_playing() && voice.at().is_none());
    }

    /// A hero with a coin right in front, and four seconds of clicks.
    fn game(clicks: &[f64]) -> Play {
        let mut project = Project::default();
        let hero = Object::cube("Hero", Color::WHITE);
        project.add(hero).unwrap();
        let mut coin = Object::cube("Coin", Color::WHITE).at(Vec3::Z * 1.2);
        coin.role = Role::Coin;
        project.add(coin).unwrap();
        // Without a goal, the coin would win.
        let mut goal = Object::cube("Goal", Color::WHITE).at(Vec3::Z * 90.0);
        goal.role = Role::Goal;
        project.add(goal).unwrap();
        if !clicks.is_empty() {
            let sound = Arc::new(Sound::read(wav(4.0, clicks)).unwrap());
            let (name, start) = ("Clicks".into(), 0.0);
            project.edit(Edit::AddSound { name, sound, start }).unwrap();
        }
        Play::new(project.document(), None, 0.0).unwrap()
    }

    /// Play as a window does. `ahead` walks to the coin.
    fn walk(voice: &mut Voice, tape: &Tape, play: &mut Play, seconds: f64, ahead: bool) {
        let go = Vec2::Y * f32::from(u8::from(ahead));
        let controls = Controls {
            go,
            ..Controls::default()
        };
        for _ in 0..(seconds * 50.0).round() as u32 {
            play.step(Duration::from_millis(20), controls);
            voice.play_along(play);
            tape.run(Duration::from_millis(20), 1.0);
        }
    }

    #[test]
    fn a_game_has_the_sound_of_its_timeline_again_and_again() {
        let tape = Tape::new(LATE);
        let mut voice = Voice::new(Box::new(tape.clone()));
        let mut play = game(&[1.0, 3.0]);
        tape.open_slowly(true);
        walk(&mut voice, &tape, &mut play, 0.5, false);
        tape.open_slowly(false);
        walk(&mut voice, &tape, &mut play, 8.0, false);
        let heard = tape.clicks();
        assert_eq!(heard.len(), 4, "{heard:?}");
        for (heard, due) in heard.iter().zip([1.0, 3.0, 5.0, 7.0]) {
            assert!((heard - due).abs() < LAG, "{heard} and not {due}");
        }
        // The game stood still for a second, and the sound goes back to it.
        tape.run(Duration::from_secs(1), 1.0);
        walk(&mut voice, &tape, &mut play, 1.5, false);
        let heard = *tape.clicks().last().unwrap();
        assert!((heard - 10.0).abs() < LAG, "{heard}");
    }

    /// The same game, with a sound of its own at a moment.
    fn with(play: &Play, project: &mut Project, moment: Moment, seconds: f64, clicks: &[f64]) {
        assert!(play.sound_of(moment).is_none());
        let sound = Arc::new(Sound::read(wav(seconds, clicks)).unwrap());
        let track = SoundTrack::whole("Own", sound, 1.0);
        project.edit(Edit::SetSoundOf(moment, Some(track))).unwrap();
    }

    #[test]
    fn music_is_as_long_as_it_is_and_goes_on_after_a_pause() {
        let tape = Tape::new(Duration::ZERO);
        let mut voice = Voice::new(Box::new(tape.clone()));
        let mut project = Project::default();
        project.add(Object::cube("Hero", Color::WHITE)).unwrap();
        let plain = Play::new(project.document(), None, 0.0).unwrap();
        // The timeline is four seconds long, and this is not.
        with(&plain, &mut project, Moment::Music, 3.0, &[0.5, 2.5]);
        let mut play = Play::new(project.document(), None, 0.0).unwrap();
        walk(&mut voice, &tape, &mut play, 5.0, false);
        voice.pause();
        assert!(!tape.is_playing());
        tape.run(Duration::from_secs(1), 1.0);
        walk(&mut voice, &tape, &mut play, 2.0, false);
        let heard = tape.clicks();
        assert_eq!(heard.len(), 5, "{heard:?}");
        for (heard, due) in heard.iter().zip([0.5, 2.5, 3.5, 6.5, 7.5]) {
            assert!((heard - due).abs() < 0.1, "{heard} and not {due}");
        }
    }

    #[test]
    fn a_file_is_heard_in_place_of_the_usual_sound() {
        let tape = Tape::new(Duration::ZERO);
        let mut voice = Voice::new(Box::new(tape.clone()));
        let mut project = Project::default();
        project.add(Object::cube("Hero", Color::WHITE)).unwrap();
        let plain = Play::new(project.document(), None, 0.0).unwrap();
        let jump = Moment::On(PlayEvent::Jumped);
        with(&plain, &mut project, jump, 0.5, &[0.1, 0.3]);
        let mut play = Play::new(project.document(), None, 0.0).unwrap();
        walk(&mut voice, &tape, &mut play, 1.0, false);
        let jump = Controls {
            jump: true,
            ..Controls::default()
        };
        play.step(Duration::from_millis(20), jump);
        voice.play_along(&play);
        tape.run(Duration::from_millis(400), 1.0);
        let heard = tape.clicks();
        assert_eq!(heard.len(), 2, "{heard:?}");
        assert!((heard[0] - 1.1).abs() < 0.05 && (heard[1] - 1.3).abs() < 0.05);
    }

    #[test]
    fn a_voice_goes_along_with_what_is_said() {
        let tape = Tape::new(Duration::ZERO);
        let mut voice = Voice::new(Box::new(tape.clone()));
        let mut project = Project::default();
        let who = project.add(Object::cube("Hero", Color::WHITE)).unwrap();
        for (name, clicks) in [("one", [0.5, 1.5]), ("two", [0.25, 0.75])] {
            let sound = Arc::new(Sound::read(wav(2.0, &clicks)).unwrap());
            let track = SoundTrack::whole(name, sound, 1.0);
            let edit = Edit::SetSoundCalled(name.into(), Some(track));
            project.edit(edit).unwrap();
        }
        let mut play = Play::new(project.document(), None, 0.0).unwrap();
        let line = |name: &str| Line::new(who, name).voice(name);
        play.talk([line("one"), line("two"), line("one")]);
        walk(&mut voice, &tape, &mut play, 1.0, false);
        // Its second click is never heard.
        play.next_line();
        walk(&mut voice, &tape, &mut play, 0.5, false);
        // It waits in the middle of the line, and goes on from there.
        voice.pause();
        tape.run(Duration::from_secs(1), 1.0);
        walk(&mut voice, &tape, &mut play, 0.5, false);
        play.stop_talking();
        walk(&mut voice, &tape, &mut play, 1.0, false);
        let heard = tape.clicks();
        assert_eq!(heard.len(), 3, "{heard:?}");
        for (heard, due) in heard.iter().zip([0.5, 1.25, 2.75]) {
            assert!((heard - due).abs() < 0.05, "{heard} and not {due}");
        }
    }

    #[test]
    fn many_at_once_are_no_louder_than_can_be() {
        for loud in [0.0, 0.5, 1.0, 3.0, 40.0] {
            assert!(soften(loud) <= 1.0 && soften(-loud) == -soften(loud));
        }
        assert_eq!(soften(0.5), 0.5);
    }

    #[test]
    fn a_coin_is_heard_without_any_sound_on_the_timeline() {
        let tape = Tape::new(Duration::ZERO);
        let mut voice = Voice::new(Box::new(tape.clone()));
        let mut play = game(&[]);
        walk(&mut voice, &tape, &mut play, 0.2, false);
        assert!(tape.is_playing() && tape.clicks().is_empty());
        walk(&mut voice, &tape, &mut play, 0.6, true);
        assert_eq!(play.score().coins, 1);
        let heard = tape.clicks();
        assert!(!heard.is_empty());
        walk(&mut voice, &tape, &mut play, 2.0, false);
        let last = *tape.clicks().last().unwrap();
        assert!(last < 1.3, "it is over: {last}");
        // More at once than there is room for.
        for _ in 0..20 {
            play.start_over();
            walk(&mut voice, &tape, &mut play, 0.6, true);
        }
        voice.stop();
        assert!(!tape.is_playing());
    }

    #[test]
    fn a_game_goes_on_without_a_device() {
        let mut silent = Voice::default();
        let tape = Tape::new(LATE);
        let mut voice = Voice::new(Box::new(tape.clone()));
        let mut play = game(&[1.0]);
        walk(&mut silent, &tape, &mut play, 0.1, true);
        walk(&mut voice, &tape, &mut play, 0.1, true);
        tape.fail("it is gone");
        assert!(voice.trouble().is_some());
        walk(&mut voice, &tape, &mut play, 0.6, true);
        assert!(!tape.is_playing() && play.score().coins == 1);
    }

    #[test]
    fn a_device_that_runs_fast_is_kept_close() {
        let tape = Tape::new(Duration::ZERO);
        let mut voice = Voice::new(Box::new(tape.clone()));
        let all: Vec<f64> = (0..8).map(|n| f64::from(n) / 2.0).collect();
        voice.play(Some(&track(&all, 0.0)), 0.0, 4.0);
        // One in eighty too many, which is far worse than any there is.
        tape.run(Duration::from_secs(16), 81.0 / 80.0);
        let heard = tape.clicks();
        assert!(heard.len() >= 32, "{heard:?}");
        for click in heard {
            let off = click - (click * 2.0).round() / 2.0;
            assert!(off.abs() < SLIP + 0.002, "{off}");
        }
    }

    /// Four seconds of video with a sound, 80 ms from the speakers.
    fn editor(clicks: &[f64]) -> (Editor, Tape) {
        let mut editor = Editor::default();
        let folder = std::env::temp_dir().join(format!("rndr-voice-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join(format!("{}.wav", clicks.len()));
        std::fs::write(&path, wav(4.0, clicks)).unwrap();
        editor.add_sound(&path);
        assert_eq!(
            editor.document().sound().unwrap().name(),
            format!("{}", clicks.len())
        );
        let _ = std::fs::remove_file(&path);
        let tape = Tape::new(LATE);
        editor.voice = Voice::new(Box::new(tape.clone()));
        (editor, tape)
    }

    /// Let time pass as a window does, with a slow frame now and then.
    fn wait(editor: &mut Editor, tape: &Tape, seconds: f64) {
        let mut left = (seconds * 100.0).round() as u64;
        for turn in 0.. {
            let part = if turn % 7 == 6 { 30 } else { 2 }.min(left);
            tape.run(Duration::from_millis(part * 10), 1.0);
            // It doesn't say all of a slow one.
            editor.advance(Duration::from_millis((part * 10).min(100)));
            left -= part;
            if left == 0 {
                break;
            }
        }
    }

    #[test]
    fn the_playhead_is_where_the_sound_is() {
        let (mut editor, tape) = editor(&[0.5, 3.5]);
        editor.act(Act::Play);
        wait(&mut editor, &tape, 2.0);
        near(&tape.clicks(), &[0.58]);
        let now = |editor: &Editor| editor.frame / 30.0;
        assert!((now(&editor) - 1.92).abs() < 1e-3, "{}", now(&editor));
        // Round again, without a hole.
        wait(&mut editor, &tape, 3.0);
        near(&tape.clicks(), &[0.58, 3.58, 4.58]);
        assert!((now(&editor) - 0.92).abs() < 1e-3);

        // Pausing is silence, and it goes on from the frame it is on.
        editor.act(Act::Play);
        assert!(!tape.is_playing());
        tape.run(Duration::from_secs(1), 1.0);
        editor.act(Act::Step(-14));
        assert_eq!(editor.on_frame(), 14);
        editor.act(Act::Play);
        wait(&mut editor, &tape, 0.5);
        let from = 14.0 / 30.0;
        near(&tape.clicks()[3..], &[6.08 + 0.5 - from]);
        // To the start stops it, as it does without a sound.
        editor.act(Act::Start);
        assert!(!tape.is_playing() && !editor.is_playing());
    }

    #[test]
    fn changes_are_heard_while_it_plays() {
        let (mut editor, tape) = editor(&[0.5, 1.5, 2.5, 3.5]);
        editor.act(Act::Play);
        wait(&mut editor, &tape, 1.0);
        assert_eq!(tape.clicks().len(), 1);
        editor.act(Act::Submit(Field::Volume, "0".into()));
        assert_eq!(editor.document().sound().unwrap().cue().volume, 0.0);
        wait(&mut editor, &tape, 1.0);
        assert_eq!(tape.clicks().len(), 1, "it is off");
        editor.act(Act::Undo);
        wait(&mut editor, &tape, 1.0);
        near(&tape.clicks()[1..], &[2.58]);

        // Dragged by hand, a second later. It is heard there when it is let go of.
        let size = [1240.0, crate::timeline::HEIGHT];
        let line = Timeline::new(120, Span::all(120), size);
        for (kind, frame) in [
            (PointerKind::Press, 60.0),
            (PointerKind::Drag, 90.0),
            (PointerKind::Release, 90.0),
        ] {
            // Its row is under that of the cube.
            let at = [line.x(frame), 65.0];
            let button = PointerButton::Left;
            editor.act(Act::Timeline(PointerEvent {
                kind,
                at,
                size,
                button,
            }));
            assert!(editor.is_playing());
            let heard = open(&editor.voice.playing.as_ref().unwrap().desk);
            let start = heard.part.as_ref().unwrap().cue.start;
            let moved = kind == PointerKind::Release;
            assert_eq!(start, if moved { 1.0 } else { 0.0 });
        }
        editor.act(Act::RemoveSound);
        assert!(!tape.is_playing() && editor.is_playing());
        let frame = editor.frame;
        editor.advance(Duration::from_millis(100));
        assert!((editor.frame - frame - 3.0).abs() < 1e-3, "it goes on");
    }

    #[test]
    fn trouble_is_told_and_the_picture_goes_on() {
        let (mut editor, tape) = editor(&[0.5]);
        editor.act(Act::Play);
        tape.fail("there is nothing to play it on");
        editor.advance(Duration::from_millis(100));
        assert_eq!(
            editor.status(),
            "Can't play the sound: there is nothing to play it on"
        );
        assert!(editor.is_playing() && editor.frame == 3.0);
        editor.act(Act::Zoom(0.5));
        editor.advance(Duration::from_millis(100));
        assert!(!tape.is_playing() && editor.frame == 6.0);
        // The next time it is tried again.
        editor.act(Act::Play);
        editor.act(Act::Play);
        assert!(tape.is_playing());
    }
}
