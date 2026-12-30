//! Plays the music beside the picture.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream, StreamConfig};

use crate::score::RATE;

type Samples = Arc<Vec<[f32; 2]>>;

/// How far the sound can be from the picture before it jumps to it.
const APART: f32 = 0.08;

#[derive(Default)]
struct Shared {
    sound: Mutex<Option<Samples>>,
    /// The next sample.
    at: AtomicUsize,
    playing: AtomicBool,
}

/// The computer's sound output. Without one, films are silent.
pub struct Speakers {
    shared: Arc<Shared>,
    /// Closes the output when it is dropped.
    _stay: mpsc::Sender<()>,
}

impl Speakers {
    /// Open what the system plays sound with.
    pub fn open() -> Self {
        let shared = Arc::new(Shared::default());
        let (stay, stop) = mpsc::channel();
        let own = Arc::clone(&shared);
        // Some take a while to open, and a stream can't go to another thread everywhere.
        std::thread::spawn(move || match start(&own) {
            Ok(_stream) => {
                // Ends with an error, when the other side is dropped.
                let _ = stop.recv();
            }
            Err(error) => eprintln!("The films are silent: {error}"),
        });
        Self {
            shared,
            _stay: stay,
        }
    }

    /// Have other music, or none.
    pub fn load(&self, sound: Option<Samples>) {
        *self.lock() = sound;
    }

    /// Play from `at` seconds, or go on if it is there already.
    pub fn follow(&self, at: f32, playing: bool) {
        self.shared.playing.store(playing, Ordering::Relaxed);
        let now = self.shared.at.load(Ordering::Relaxed) as f32 / RATE as f32;
        if (now - at).abs() > APART {
            let sample = (at.max(0.0) * RATE as f32) as usize;
            self.shared.at.store(sample, Ordering::Relaxed);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Samples>> {
        self.shared
            .sound
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

fn start(shared: &Arc<Shared>) -> Result<Stream, String> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or("there is nothing to play sound on")?;
    let config = device.default_output_config().map_err(|e| e.to_string())?;
    let format = config.sample_format();
    let config = config.config();
    let stream = match format {
        SampleFormat::F32 => stream::<f32>(&device, config, shared),
        SampleFormat::I16 => stream::<i16>(&device, config, shared),
        SampleFormat::I32 => stream::<i32>(&device, config, shared),
        SampleFormat::U8 => stream::<u8>(&device, config, shared),
        other => return Err(format!("{other} sound isn't supported")),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

fn stream<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: StreamConfig,
    shared: &Arc<Shared>,
) -> Result<Stream, cpal::Error> {
    let shared = Arc::clone(shared);
    let channels = usize::from(config.channels).max(1);
    let step = RATE as f64 / f64::from(config.sample_rate);
    // Between two samples, when the output has another rate.
    let mut part = 0.0;
    // Follows whether it plays, so that it doesn't click.
    let mut loud = 0.0_f32;
    device.build_output_stream(
        config,
        move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
            // Never waits for the picture.
            let sound = match shared.sound.try_lock() {
                Ok(sound) => sound.clone(),
                Err(_) => None,
            };
            let playing = shared.playing.load(Ordering::Relaxed) && sound.is_some();
            let mut at = shared.at.load(Ordering::Relaxed);
            let first = at;
            for frame in out.chunks_mut(channels) {
                loud += (f32::from(u8::from(playing)) - loud) * 0.002;
                let sample = sound.as_ref().and_then(|sound| sound.get(at));
                let sample = sample.copied().unwrap_or_default();
                for (side, to) in frame.iter_mut().enumerate() {
                    let value = if side < 2 { sample[side] * loud } else { 0.0 };
                    *to = T::from_sample(value);
                }
                if playing {
                    part += step;
                    at += part as usize;
                    part = part.fract();
                }
            }
            // Unless the picture jumped meanwhile.
            let _ = shared
                .at
                .compare_exchange(first, at, Ordering::Relaxed, Ordering::Relaxed);
        },
        |error| eprintln!("The sound stopped: {error}"),
        None,
    )
}
