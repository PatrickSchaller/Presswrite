//! Microphone capture with cpal (WASAPI shared mode). The capture callback
//! mixes to mono, updates the level meter, and hands the samples to the
//! speech engine, which resamples to 16 kHz on its own thread.

use super::{AppEvent, post};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, SizedSample, Stream, StreamConfig};
use presswrite::engine::{self, Engine};
use presswrite::vocabulary::Vocabulary;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// Recording stops when this is dropped.
pub struct Microphone {
    _source: Source,
    /// The device and its format, for the log.
    pub description: String,
}

enum Source {
    Device { _stream: Stream },
    File(Arc<AtomicBool>),
}

impl Drop for Source {
    fn drop(&mut self) {
        if let Source::File(stop) = self {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

/// For automated tests: a WAV file that stands in for the microphone.
pub fn test_audio() -> Option<std::path::PathBuf> {
    std::env::var_os("PRESSWRITE_TEST_AUDIO").map(Into::into)
}

/// The most recent buffer's RMS level, stored as `f32` bits for the overlay.
pub type Level = Arc<AtomicU32>;

/// The names of the microphones Windows knows about, for the tray menu.
pub fn microphones() -> Vec<String> {
    cpal::default_host()
        .input_devices()
        .map(|devices| devices.map(|device| device.to_string()).collect())
        .unwrap_or_default()
}

/// Starts recording from the microphone named `microphone`, or the Windows
/// default input device when that's empty or no longer connected.
pub fn start(
    id: u64,
    engine: &Engine,
    microphone: &str,
    vocabulary: Arc<Vocabulary>,
    cancel: Arc<AtomicBool>,
    level: Level,
    preview: bool,
) -> Result<Microphone, String> {
    if let Some(path) = test_audio() {
        return play_file(&path, id, engine, vocabulary, cancel, level, preview);
    }
    let host = cpal::default_host();
    let chosen = if microphone.is_empty() {
        None
    } else {
        host.input_devices()
            .ok()
            .and_then(|mut devices| devices.find(|device| device.to_string() == microphone))
    };
    let missing = if !microphone.is_empty() && chosen.is_none() {
        format!(" · {microphone} isn’t connected, so using the default")
    } else {
        String::new()
    };
    let device = match chosen {
        Some(device) => device,
        None => host
            .default_input_device()
            .ok_or("No microphone found. Check Sound settings.")?,
    };
    let supported = device
        .default_input_config()
        .map_err(|e| format!("The microphone isn’t available: {e}"))?;
    let format = supported.sample_format();
    let config: StreamConfig = supported.into();
    let description = format!(
        "{device} · {} Hz · {} ch · {format:?}{missing}",
        config.sample_rate, config.channels
    );
    engine.begin(id, config.sample_rate, vocabulary, cancel, preview);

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
    Ok(Microphone {
        _source: Source::Device { _stream: stream },
        description,
    })
}

/// Feeds a WAV file at speaking pace, then silence, until stopped.
fn play_file(
    path: &std::path::Path,
    id: u64,
    engine: &Engine,
    vocabulary: Arc<Vocabulary>,
    cancel: Arc<AtomicBool>,
    level: Level,
    preview: bool,
) -> Result<Microphone, String> {
    let mut reader = hound::WavReader::open(path).map_err(|e| format!("Test audio: {e}"))?;
    let spec = reader.spec();
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().filter_map(Result::ok).collect(),
        hound::SampleFormat::Int => {
            let scale = (1_i64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .samples::<i32>()
                .filter_map(Result::ok)
                .map(|s| s as f32 / scale)
                .collect()
        }
    };
    let channels = spec.channels.max(1) as usize;
    let mono: Vec<f32> = samples
        .chunks(channels)
        .map(|frame| frame.iter().sum::<f32>() / channels as f32)
        .collect();
    let rate = spec.sample_rate;
    engine.begin(id, rate, vocabulary, cancel, preview);

    let stop = Arc::new(AtomicBool::new(false));
    let (engine, running) = (engine.clone(), stop.clone());
    std::thread::spawn(move || {
        let chunk = (rate / 100) as usize; // 10 ms
        let started = std::time::Instant::now();
        let mut sent = 0usize;
        while !running.load(Ordering::Relaxed) && sent < rate as usize * engine::MAX_SECONDS {
            let piece = if sent < mono.len() {
                mono[sent..(sent + chunk).min(mono.len())].to_vec()
            } else {
                vec![0.0; chunk]
            };
            sent += piece.len();
            let rms = (piece.iter().map(|s| s * s).sum::<f32>() / piece.len() as f32).sqrt();
            level.store(rms.to_bits(), Ordering::Relaxed);
            engine.audio(id, piece);
            let due = std::time::Duration::from_secs_f64(sent as f64 / rate as f64);
            if let Some(wait) = due.checked_sub(started.elapsed()) {
                std::thread::sleep(wait);
            }
        }
    });
    Ok(Microphone {
        _source: Source::File(stop),
        description: format!("test audio {} · {rate} Hz", path.display()),
    })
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
