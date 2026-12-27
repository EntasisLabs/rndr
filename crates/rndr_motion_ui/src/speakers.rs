//! The computer's own sound output.

use std::any::Any;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, FromSample, SampleFormat, SizedSample, Stream, StreamConfig};

use web_time::Instant;

use crate::playback::{Device, Mixer};

/// What the system plays sound with now. It is opened again each time, so it
/// changes when headphones go in.
pub struct Speakers;

#[cfg(target_arch = "wasm32")]
impl Device for Speakers {
    /// A browser plays nothing before the first key or click on its page.
    fn play(&mut self, mixer: Mixer) -> Box<dyn Any + Send> {
        let complain = mixer.complaint();
        match start(mixer) {
            Ok(stream) => Box::new(stream),
            Err(error) => {
                complain(plain(&error));
                Box::new(())
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Device for Speakers {
    fn play(&mut self, mixer: Mixer) -> Box<dyn Any + Send> {
        let (stay, stop) = mpsc::channel::<()>();
        let complain = mixer.complaint();
        let failed = mixer.complaint();
        // Some take a while to open, and a stream can't go to another thread
        // everywhere.
        let thread = std::thread::Builder::new().name("sound".into());
        let started = thread.spawn(move || match start(mixer) {
            Ok(_stream) => {
                // Ends with an error, when the other side is dropped.
                let _ = stop.recv();
            }
            Err(error) => complain(plain(&error)),
        });
        if let Err(error) = started {
            failed(error.to_string());
        }
        Box::new(stay)
    }
}

fn plain(error: &cpal::Error) -> String {
    match error.kind() {
        ErrorKind::DeviceNotAvailable | ErrorKind::HostUnavailable => {
            "there is nothing to play it on".into()
        }
        ErrorKind::DeviceBusy => "another program is using the speakers".into(),
        _ => error.to_string(),
    }
}

fn start(mixer: Mixer) -> Result<Stream, cpal::Error> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or(ErrorKind::DeviceNotAvailable)?;
    let config = device.default_output_config()?;
    let format = config.sample_format();
    let config = config.config();
    let stream = match format {
        SampleFormat::F32 => stream::<f32>(&device, config, mixer),
        SampleFormat::I16 => stream::<i16>(&device, config, mixer),
        SampleFormat::I32 => stream::<i32>(&device, config, mixer),
        SampleFormat::U8 => stream::<u8>(&device, config, mixer),
        _ => Err(ErrorKind::UnsupportedConfig.into()),
    }?;
    stream.play()?;
    Ok(stream)
}

fn stream<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: StreamConfig,
    mut mixer: Mixer,
) -> Result<Stream, cpal::Error> {
    let complain = mixer.complaint();
    let mut part = Vec::new();
    device.build_output_stream(
        config,
        move |out: &mut [T], info: &cpal::OutputCallbackInfo| {
            let time = info.timestamp();
            let late = time.playback.saturating_duration_since(time.callback);
            // More than this is a mistake.
            let heard = Instant::now() + late.min(Duration::from_secs(1));
            part.resize(out.len(), 0.0);
            let channels = usize::from(config.channels);
            mixer.fill(&mut part, channels, config.sample_rate, heard);
            for (to, from) in out.iter_mut().zip(&part) {
                *to = T::from_sample(*from);
            }
        },
        move |error| match error.kind() {
            // It goes on after these.
            ErrorKind::Xrun | ErrorKind::RealtimeDenied | ErrorKind::DeviceChanged => {}
            _ => complain(plain(&error)),
        },
        None,
    )
}
