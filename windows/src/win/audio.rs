//! Microphone capture with cpal (WASAPI shared mode). The capture callback
//! mixes to mono, updates the level meter, and hands the samples to the
//! speech engine, which resamples to 16 kHz on its own thread.

use super::{AppEvent, post};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, SizedSample, Stream, StreamConfig};
use presswrite::engine::Engine;
use presswrite::vocabulary::Vocabulary;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// Recording stops when this is dropped.
pub struct Microphone {
    _stream: Stream,
}

/// The most recent buffer's RMS level, stored as `f32` bits for the overlay.
pub type Level = Arc<AtomicU32>;

pub fn start(
    id: u64,
    engine: &Engine,
    vocabulary: Arc<Vocabulary>,
    cancel: Arc<AtomicBool>,
    level: Level,
) -> Result<Microphone, String> {
    let host = cpal::default_host();
    let device = host
        .default_input_device()
        .ok_or("No microphone found. Check Sound settings.")?;
    let supported = device
        .default_input_config()
        .map_err(|e| format!("The microphone isn’t available: {e}"))?;
    let format = supported.sample_format();
    let config: StreamConfig = supported.into();
    engine.begin(id, config.sample_rate, vocabulary, cancel);

    let stream = match format {
        SampleFormat::F32 => build::<f32>(&device, &config, id, engine.clone(), level, |s| s),
        SampleFormat::I16 => build::<i16>(&device, &config, id, engine.clone(), level, |s| {
            s as f32 / 32_768.0
        }),
        SampleFormat::I32 => build::<i32>(&device, &config, id, engine.clone(), level, |s| {
            s as f32 / 2_147_483_648.0
        }),
        SampleFormat::U16 => build::<u16>(&device, &config, id, engine.clone(), level, |s| {
            (s as f32 - 32_768.0) / 32_768.0
        }),
        other => return Err(format!("Unsupported microphone format {other:?}.")),
    }?;
    stream
        .play()
        .map_err(|e| format!("Couldn’t start the microphone: {e}"))?;
    Ok(Microphone { _stream: stream })
}

fn build<T: SizedSample + Send + 'static>(
    device: &cpal::Device,
    config: &StreamConfig,
    id: u64,
    engine: Engine,
    level: Level,
    convert: fn(T) -> f32,
) -> Result<Stream, String> {
    let channels = config.channels.max(1) as usize;
    device
        .build_input_stream::<T, _, _>(
            *config,
            move |data: &[T], _| {
                let mono: Vec<f32> = data
                    .chunks(channels)
                    .map(|frame| frame.iter().map(|&s| convert(s)).sum::<f32>() / channels as f32)
                    .collect();
                if mono.is_empty() {
                    return;
                }
                let rms = (mono.iter().map(|s| s * s).sum::<f32>() / mono.len() as f32).sqrt();
                level.store(rms.to_bits(), Ordering::Relaxed);
                engine.audio(id, mono);
            },
            move |error| {
                // Xruns are brief glitches; anything else means the device went away.
                if !matches!(error.kind(), cpal::ErrorKind::Xrun) {
                    post(AppEvent::MicrophoneFailed { id });
                }
            },
            None,
        )
        .map_err(|e| format!("Couldn’t open the microphone: {e}"))
}
