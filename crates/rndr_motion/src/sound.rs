//! A sound, and where it goes in the video.

use std::io::{self, Cursor, Write};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::{probe::Hint, TrackType};
use symphonia::core::io::MediaSourceStream;

use crate::document::packed::{self, Packed};
use crate::model::guarded;

/// The most bytes of a file, since a document has all of it in it.
const BYTES: usize = 64 << 20;
/// The most samples, which is 20 minutes of 48000 a second.
const SAMPLES: usize = 48_000 * 60 * 20;
/// How many samples each number of the waveform is for.
const CHUNK: usize = 256;
/// The latest a sound can start, and the longest it can be, in seconds.
const LATEST: f32 = 100_000.0;
/// How far past its end a cue can go, for rounding and for decoders that
/// disagree. It is silent there.
const SLACK: f32 = 0.1;
/// The loudest it can be made.
const LOUDEST: f32 = 2.0;

/// The contents of a WAV, MP3 or M4A file, ready to play.
pub struct Sound {
    file: Arc<[u8]>,
    rate: u32,
    /// Left and right.
    samples: Vec<[i16; 2]>,
    /// The loudest sample of each [`CHUNK`].
    peaks: Vec<u16>,
}

impl std::fmt::Debug for Sound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Sound({} seconds)", self.seconds())
    }
}

impl PartialEq for Sound {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other) || self.file == other.file
    }
}

impl Eq for Sound {}

impl Packed for Sound {
    fn file(&self) -> &[u8] {
        self.file()
    }
    fn read(file: Vec<u8>) -> Result<Self, String> {
        Self::read(file)
    }
}

impl Sound {
    /// Read the contents of a `.wav`, `.mp3`, `.m4a` or `.aac` file. What is
    /// damaged in it is left out, when the rest can be played.
    pub fn read(file: Vec<u8>) -> Result<Self, String> {
        if file.len() > BYTES {
            return Err("it is larger than 64 MB. An MP3 of it would be smaller".into());
        }
        let file = Arc::<[u8]>::from(file);
        let (rate, mut samples) = guarded(|| decode(Arc::clone(&file)))?;
        let quiet = guarded(|| Ok(lead_in(&file, rate)))?;
        if quiet < samples.len() {
            samples.drain(..quiet);
        }
        samples.shrink_to_fit();
        let loud = |chunk: &[[i16; 2]]| {
            let all = chunk.iter().flatten().map(|s| s.unsigned_abs());
            all.max().unwrap_or(0)
        };
        Ok(Self {
            peaks: samples.chunks(CHUNK).map(loud).collect(),
            file,
            rate,
            samples,
        })
    }

    /// What [`Self::read`] read.
    pub fn file(&self) -> &[u8] {
        &self.file
    }

    /// How long all of it is.
    pub fn seconds(&self) -> f32 {
        (self.samples.len() as f64 / f64::from(self.rate)) as f32
    }

    /// How loud it gets between two times of its own, from 0 to 1. This is for
    /// drawing its waveform, and is a little wider than asked.
    pub fn loudest(&self, from: f32, to: f32) -> f32 {
        let chunk = |seconds: f32| (seconds * self.rate as f32 / CHUNK as f32) as usize;
        let from = chunk(from).min(self.peaks.len());
        let to = (chunk(to) + 1).clamp(from, self.peaks.len());
        let loud = self.peaks[from..to].iter().max();
        f32::from(*loud.unwrap_or(&0)) / 32768.0
    }

    /// How many samples a second it has, and those of the first `seconds`, both sides as one.
    pub(crate) fn mono(&self, seconds: f32) -> (f32, impl Iterator<Item = f32> + '_) {
        let count = (seconds * self.rate as f32) as usize;
        let one = |[l, r]: &[i16; 2]| (f32::from(*l) + f32::from(*r)) / 65536.0;
        (self.rate as f32, self.samples.iter().take(count).map(one))
    }

    /// What is heard at a time of the video, left and right. Each is from -1 to 1,
    /// or as far past that as the cue makes it louder.
    pub fn at(&self, cue: &Cue, seconds: f64) -> [f32; 2] {
        let into = seconds - f64::from(cue.start);
        if into < 0.0 || into >= f64::from(cue.length) {
            return [0.0; 2];
        }
        let at = (into + f64::from(cue.skip)) * f64::from(self.rate);
        let along = at.fract() as f32;
        let sample = |at: usize| self.samples.get(at).copied().unwrap_or_default();
        let (a, b) = (sample(at as usize), sample(at as usize + 1));
        [0, 1].map(|side| {
            let [a, b] = [a[side], b[side]].map(|s| f32::from(s) / 32768.0);
            (a + (b - a) * along) * cue.volume
        })
    }
}

/// Where a sound is on the timeline, in seconds, and how loud. The frame rate
/// makes no difference to it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cue {
    /// When it starts in the video.
    pub start: f32,
    /// How much of the sound is left out at the front.
    pub skip: f32,
    /// How long it goes on. What is after the end of the video isn't heard.
    pub length: f32,
    /// 1 is as loud as the file, and 2 is the most.
    pub volume: f32,
}

impl Cue {
    /// When it ends in the video.
    pub fn end(&self) -> f32 {
        self.start + self.length
    }
}

/// Why a cue can't be used.
pub(crate) enum Misfit {
    Volume,
    Place,
}

/// The sound of a document.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SoundTrack {
    pub(crate) name: String,
    #[serde(with = "packed", rename = "file")]
    pub(crate) sound: Arc<Sound>,
    pub(crate) cue: Cue,
}

impl SoundTrack {
    /// All of `sound`, at a `volume` where 1 is as loud as its file. This is for
    /// [`Edit::SetSoundOf`](crate::Edit::SetSoundOf).
    pub fn whole(name: impl Into<String>, sound: Arc<Sound>, volume: f32) -> Self {
        let mut track = Self::new(name.into(), sound, 0.0);
        track.cue.volume = volume;
        track
    }

    /// All of `sound`, from `start` on.
    pub(crate) fn new(name: String, sound: Arc<Sound>, start: f32) -> Self {
        let cue = Cue {
            start,
            skip: 0.0,
            length: sound.seconds(),
            volume: 1.0,
        };
        Self { name, sound, cue }
    }

    /// What people call it.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The sound itself.
    pub fn sound(&self) -> &Arc<Sound> {
        &self.sound
    }

    /// Where it is on the timeline.
    pub fn cue(&self) -> Cue {
        self.cue
    }

    pub(crate) fn check(&self) -> Result<(), Misfit> {
        let Cue {
            start,
            skip,
            length,
            volume,
        } = self.cue;
        if !(0.0..=LOUDEST).contains(&volume) {
            return Err(Misfit::Volume);
        }
        let fits = (0.0..=LATEST).contains(&start)
            && skip >= 0.0
            && length > 0.0
            && skip + length <= self.sound.seconds() + SLACK;
        fits.then_some(()).ok_or(Misfit::Place)
    }

    /// Write what is heard in a video of `seconds` as a WAV file. It ends when
    /// the sound does, or the video.
    pub fn write_wav(&self, seconds: f64, mut to: impl Write) -> io::Result<()> {
        let Sound { rate, samples, .. } = &*self.sound;
        let count = |seconds: f32| (f64::from(seconds) * f64::from(*rate)).round() as usize;
        let (start, skip) = (count(self.cue.start), count(self.cue.skip));
        let last = (seconds * f64::from(*rate)).round() as usize;
        let count = (start + count(self.cue.length)).min(last);
        let bytes = u32::try_from(count * 4).ok().filter(|b| *b < u32::MAX - 36);
        let bytes = bytes.ok_or_else(|| io::Error::other("the sound starts too late"))?;

        to.write_all(b"RIFF")?;
        to.write_all(&(36 + bytes).to_le_bytes())?;
        to.write_all(b"WAVEfmt \x10\0\0\0\x01\0\x02\0")?;
        to.write_all(&rate.to_le_bytes())?;
        to.write_all(&(rate * 4).to_le_bytes())?;
        to.write_all(b"\x04\0\x10\0data")?;
        to.write_all(&bytes.to_le_bytes())?;
        for at in 0..count {
            let sample = at.checked_sub(start).and_then(|at| samples.get(at + skip));
            for side in sample.copied().unwrap_or_default() {
                // Too loud stays as loud as it can be.
                let side = (f32::from(side) * self.cue.volume).round() as i16;
                to.write_all(&side.to_le_bytes())?;
            }
        }
        to.flush()
    }
}

/// How many samples a second, and all of them.
fn decode(file: Arc<[u8]>) -> Result<(u32, Vec<[i16; 2]>), String> {
    const OTHER: &str = "it isn't a WAV, MP3 or M4A file, or it is damaged";
    let stream = MediaSourceStream::new(Box::new(Cursor::new(file)), Default::default());
    let probed = symphonia::default::get_probe().probe(
        &Hint::new(),
        stream,
        Default::default(),
        Default::default(),
    );
    let mut format = probed.map_err(|_| OTHER)?;
    let track = format.default_track(TrackType::Audio);
    let track = track.ok_or("there is no sound in it")?;
    let id = track.id;
    let kind = track.codec_params.as_ref().and_then(|c| c.audio());
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(kind.ok_or(OTHER)?, &AudioDecoderOptions::default())
        .map_err(|_| "its kind of sound isn't supported. Save it as an MP3 or a WAV")?;

    let mut rate = 0;
    let mut samples = Vec::new();
    let mut part: Vec<f32> = Vec::new();
    // Damage ends some files early. What is before it still plays.
    while let Ok(Some(packet)) = format.next_packet() {
        if packet.track_id != id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            Err(Error::DecodeError(_)) => continue,
            Err(_) => break,
        };
        let channels = decoded.spec().channels().count();
        let now = decoded.spec().rate();
        if rate == 0 {
            rate = now;
        }
        if channels == 0 || now != rate {
            continue;
        }
        part.resize(decoded.samples_interleaved(), 0.0);
        decoded.copy_to_slice_interleaved(&mut part);
        samples.extend(part.chunks_exact(channels).map(both));
        if samples.len() > SAMPLES {
            return Err("it is too long. 20 minutes is the most".into());
        }
    }
    if samples.is_empty() || !(1000..=384_000).contains(&rate) {
        return Err("there is no sound in it that can be played".into());
    }
    Ok((rate, samples))
}

/// One sample of every channel as left and right.
fn both(channels: &[f32]) -> [i16; 2] {
    let sides = match channels {
        [one] => [*one; 2],
        // What is in the middle and behind goes to both.
        [left, right, others @ ..] => {
            let others = others.iter().sum::<f32>() * 0.5;
            [left + others, right + others]
        }
        [] => [0.0; 2],
    };
    sides.map(|side| (side * 32768.0) as i16)
}

/// How many samples come before the sound itself in an M4A file. An encoder
/// needs a few, and the file says how many, but the decoder doesn't look.
fn lead_in(file: &[u8], rate: u32) -> usize {
    fn find<'a>(of: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
        atoms(of).find(|(k, _)| k == kind).map(|(_, inside)| inside)
    }
    let number = |of: &[u8], at: usize, long: bool| -> Option<u64> {
        let of = of.get(at..at + if long { 8 } else { 4 })?;
        Some(of.iter().fold(0, |sum, byte| sum << 8 | u64::from(*byte)))
    };
    let quiet = |track: &[u8]| {
        let media = find(track, b"mdia")?;
        find(find(media, b"minf")?, b"smhd")?;
        let header = find(media, b"mdhd")?;
        let long = *header.first()? == 1;
        let scale = number(header, if long { 20 } else { 12 }, false)?;
        let edits = find(find(track, b"edts")?, b"elst")?;
        let long = *edits.first()? == 1;
        let (size, from) = if long { (20, 8) } else { (12, 4) };
        let count = number(edits, 4, false)?.min(16) as usize;
        let mut starts = (0..count).filter_map(|n| number(edits, 8 + n * size + from, long));
        // All ones is a pause, and not a place in the sound.
        let top = if long { 63 } else { 31 };
        let start = starts.find(|start| start >> top == 0)?;
        (scale > 0).then_some(start as f64 / scale as f64)
    };
    let tracks = find(file, b"moov").into_iter().flat_map(atoms);
    let mut tracks = tracks.filter(|(kind, _)| kind == b"trak");
    let quiet = tracks.find_map(|(_, track)| quiet(track)).unwrap_or(0.0);
    // An encoder's is well under this. Anything longer is an edit of the film.
    if quiet < 0.2 {
        (quiet * f64::from(rate)).round() as usize
    } else {
        0
    }
}

/// The parts of an M4A file, or of a part of one.
fn atoms(mut rest: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    std::iter::from_fn(move || {
        let head = rest.first_chunk::<8>()?;
        let kind = [head[4], head[5], head[6], head[7]];
        let short = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
        let (from, to) = match short {
            0 => (8, rest.len()),
            1 => {
                let long = u64::from_be_bytes(*rest.get(8..)?.first_chunk()?);
                (16, usize::try_from(long).ok()?)
            }
            size => (8, size as usize),
        };
        let inside = rest.get(from..to.min(rest.len()))?;
        rest = rest.get(to..).unwrap_or_default();
        Some((kind, inside))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Document, Edit, EditError, Project};

    const RATE: u32 = 8000;

    /// A WAV file that is silent but for a short click at each of `clicks`, in
    /// seconds.
    fn wav(seconds: f32, clicks: &[f32]) -> Vec<u8> {
        let mut samples = vec![[0_i16; 2]; (seconds * RATE as f32) as usize];
        for click in clicks {
            samples[(click * RATE as f32) as usize] = [16384, -16384];
        }
        let sound = Arc::new(Sound {
            file: Arc::default(),
            rate: RATE,
            samples,
            peaks: Vec::new(),
        });
        let mut file = Vec::new();
        let track = SoundTrack::new("Clicks".into(), sound, 0.0);
        track.write_wav(1e6, &mut file).unwrap();
        file
    }

    /// When the clicks in a WAV file are.
    fn clicks(file: Vec<u8>) -> Vec<f32> {
        let sound = Sound::read(file).unwrap();
        let samples = sound.samples.iter().enumerate();
        let loud = samples.filter(|(_, s)| s[0] > 1000);
        loud.map(|(at, _)| at as f32 / RATE as f32).collect()
    }

    fn project() -> Project {
        let mut project = Project::default();
        let sound = Arc::new(Sound::read(wav(2.0, &[0.5, 1.5])).unwrap());
        let name = "Clicks".into();
        let start = 1.0;
        project.edit(Edit::AddSound { name, sound, start }).unwrap();
        project
    }

    fn cue(project: &Project) -> Cue {
        project.document().sound().unwrap().cue()
    }

    #[test]
    fn a_wav_reads_back_as_it_was() {
        let sound = Sound::read(wav(2.0, &[0.5])).unwrap();
        assert_eq!((sound.rate, sound.seconds()), (RATE, 2.0));
        assert_eq!(sound.samples[4000], [16384, -16384]);
        assert_eq!(sound.loudest(0.45, 0.55), 0.5);
        assert_eq!(sound.loudest(1.0, 9e9), 0.0);
        assert_eq!(sound.loudest(5.0, 1.0), 0.0);
    }

    #[test]
    fn a_sound_is_placed_trimmed_and_cut_at_the_end_of_the_video() {
        let mut project = project();
        let whole = cue(&project);
        let heard = |project: &Project, seconds| {
            let mut file = Vec::new();
            let track = project.document().sound().unwrap();
            track.write_wav(seconds, &mut file).unwrap();
            // Playing says the same as writing.
            let sound = track.sound();
            let at = |n| sound.at(&track.cue(), f64::from(n) / f64::from(RATE));
            let all = (0..(seconds * f64::from(RATE)) as u32).filter(|n| at(*n)[0] > 0.03);
            let all: Vec<f32> = all.map(|n| n as f32 / RATE as f32).collect();
            let written = clicks(file);
            assert_eq!(written, all);
            written
        };
        assert_eq!(heard(&project, 4.0), [1.5, 2.5]);
        assert_eq!(heard(&project, 2.0), [1.5]);
        let trimmed = Cue {
            start: 0.25,
            skip: 0.25,
            length: 1.0,
            ..whole
        };
        project.edit(Edit::SetSound(trimmed)).unwrap();
        assert_eq!(heard(&project, 4.0), [0.5]);
        // Too loud stays at the top, and doesn't come out the other side.
        let volume = 2.0;
        project
            .edit(Edit::SetSound(Cue { volume, ..whole }))
            .unwrap();
        let mut file = Vec::new();
        let track = project.document().sound().unwrap();
        track.write_wav(4.0, &mut file).unwrap();
        assert_eq!(
            Sound::read(file).unwrap().samples[12000],
            [i16::MAX, i16::MIN]
        );
    }

    #[test]
    fn every_change_can_be_undone_and_bad_ones_are_refused() {
        let mut project = project();
        let whole = cue(&project);
        let start = 2.0;
        for edit in [
            Edit::SetSound(Cue { start, ..whole }),
            Edit::SetSound(Cue {
                volume: 0.0,
                ..whole
            }),
            Edit::RemoveSound,
        ] {
            let before = project.document().clone();
            project.edit(edit).unwrap();
            assert_ne!(project.document(), &before);
            project.undo();
            assert_eq!(project.document(), &before);
        }
        let before = project.document().clone();
        for (cue, error) in [
            (
                Cue {
                    start: -0.1,
                    ..whole
                },
                EditError::Cue,
            ),
            (
                Cue {
                    start: f32::NAN,
                    ..whole
                },
                EditError::Cue,
            ),
            (Cue { skip: 1.0, ..whole }, EditError::Cue),
            (
                Cue {
                    skip: -1.0,
                    ..whole
                },
                EditError::Cue,
            ),
            (
                Cue {
                    length: 0.0,
                    ..whole
                },
                EditError::Cue,
            ),
            (
                Cue {
                    length: f32::INFINITY,
                    ..whole
                },
                EditError::Cue,
            ),
            (
                Cue {
                    volume: 2.1,
                    ..whole
                },
                EditError::Volume,
            ),
            (
                Cue {
                    volume: f32::NAN,
                    ..whole
                },
                EditError::Volume,
            ),
        ] {
            assert_eq!(project.edit(Edit::SetSound(cue)), Err(error));
        }
        assert_eq!(project.document(), &before);
        project.edit(Edit::RemoveSound).unwrap();
        for edit in [Edit::RemoveSound, Edit::SetSound(whole)] {
            assert_eq!(project.edit(edit), Err(EditError::NoSound));
        }
    }

    #[test]
    fn a_new_frame_rate_leaves_it_at_the_same_time() {
        let mut project = project();
        let before = cue(&project);
        project.edit(Edit::SetFps(7)).unwrap();
        assert_eq!(cue(&project), before);
    }

    #[test]
    fn it_is_kept_in_the_file_and_older_files_have_none() {
        let project = project();
        let text = project.document().to_json();
        let read = Document::from_json(&text).unwrap();
        assert_eq!(&read, project.document());
        assert_eq!(read.sound().unwrap().sound().samples.len(), 16000);
        for (from, to) in [
            ("\"start\": 1.0", "\"start\": -1.0"),
            ("\"start\": 1.0", "\"start\": 1e30"),
            ("\"length\": 2.0", "\"length\": 9.0"),
            ("\"volume\": 1.0", "\"volume\": 50.0"),
            ("\"name\": \"Clicks\"", "\"name\": \"\""),
            ("\"file\": \"Ukl", "\"file\": \"AAA"),
            ("\"file\": \"Ukl", "\"file\": \"!"),
        ] {
            assert!(text.contains(from), "{from}");
            let error = Document::from_json(&text.replace(from, to));
            assert!(error.is_err(), "{to}");
        }
        let empty = Document::default().to_json();
        assert!(!empty.contains("sound"));
        assert_eq!(Document::from_json(&empty).unwrap(), Document::default());
    }

    #[test]
    fn mp3_and_m4a_files_start_when_they_should() {
        // Half a second of a beep that starts at 0.2, from ffmpeg. An encoder puts
        // silence before it that a player has to take off again.
        for file in [
            &include_bytes!("../tests/beep.mp3")[..],
            &include_bytes!("../tests/beep.m4a")[..],
        ] {
            let sound = Sound::read(file.to_vec()).unwrap();
            let start = sound.samples.iter().position(|s| s[0] > 3000).unwrap();
            let start = start as f32 / sound.rate as f32;
            assert!((start - 0.2).abs() < 0.005, "{start}");
        }
    }

    #[test]
    fn a_damaged_file_never_panics() {
        for file in [
            wav(0.5, &[0.1]),
            include_bytes!("../tests/beep.mp3").to_vec(),
            include_bytes!("../tests/beep.m4a").to_vec(),
        ] {
            let mut seed = 7_u32;
            let mut random = |below: usize| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 8) as usize % below
            };
            for _ in 0..60 {
                let mut bad = file.clone();
                for _ in 0..=random(8) {
                    // Most of what can go wrong is said near the start.
                    let at = random(bad.len()).min(random(bad.len() * 2));
                    bad[at] = random(256) as u8;
                }
                bad.truncate(bad.len() - random(bad.len() / 2));
                let _ = Sound::read(bad.clone());
                lead_in(&bad, 48000);
            }
        }
        for file in [vec![], b"RIFF".to_vec(), vec![0; 5000], vec![255; 5000]] {
            let error = Sound::read(file).unwrap_err();
            assert!(error.contains("damaged"), "{error}");
        }
        let error = Sound::read(vec![0; BYTES + 1]).unwrap_err();
        assert!(error.contains("64 MB"), "{error}");
        let empty = Sound::read(wav(0.0, &[])).unwrap_err();
        assert!(empty.contains("no sound"), "{empty}");
    }
}
