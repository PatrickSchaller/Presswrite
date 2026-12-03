//! Speech recognition on one long-lived worker thread.
//!
//! The thread keeps the Whisper model loaded between dictations. While you
//! talk, it resamples microphone audio to 16 kHz and decodes completed
//! sections (see `segmenter`), so only the last few seconds are left when you
//! release. Ported from `Transcriber` and `TranscriptionSession` in
//! `Sources/Transcription.swift`.

use crate::cleanup;
use crate::resample::Resampler;
use crate::segmenter::{self, PauseSegmenter, SAMPLE_RATE};
use crate::vocabulary::Vocabulary;
use std::ffi::{CStr, c_char, c_void};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState,
};

pub const MAX_SECONDS: usize = 180;

/// Sends whisper.cpp's own messages to `sink` instead of stderr, one line at
/// a time. Keeps warnings, errors, and the lines that say which GPU is used.
pub fn route_native_logs(sink: fn(&str)) {
    if SINK.set(sink).is_ok() {
        unsafe {
            whisper_rs::whisper_rs_sys::whisper_log_set(Some(native_log), std::ptr::null_mut());
            whisper_rs::whisper_rs_sys::ggml_log_set(Some(native_log), std::ptr::null_mut());
        }
    }
}

static SINK: OnceLock<fn(&str)> = OnceLock::new();
static PENDING: Mutex<(String, i64)> = Mutex::new((String::new(), 0));

unsafe extern "C" fn native_log(
    level: whisper_rs::whisper_rs_sys::ggml_log_level,
    text: *const c_char,
    _: *mut c_void,
) {
    const INFO: i64 = 2;
    const WARN: i64 = 3;
    const CONTINUE: i64 = 5;
    let (Some(sink), false) = (SINK.get(), text.is_null()) else {
        return;
    };
    let text = unsafe { CStr::from_ptr(text) }.to_string_lossy();
    let Ok(mut pending) = PENDING.lock() else {
        return;
    };
    if level as i64 != CONTINUE {
        pending.1 = level as i64;
    }
    pending.0.push_str(&text);
    while let Some(end) = pending.0.find('\n') {
        let line: String = pending.0.drain(..=end).collect();
        let line = line.trim_end();
        let lower = line.to_ascii_lowercase();
        let about_gpu = ["vulkan", "cuda", "gpu", "backend", "device"]
            .iter()
            .any(|word| lower.contains(word));
        // Vulkan names the graphics card only in its debug lines, and has few.
        let vulkan = line.starts_with("ggml_vulkan:");
        if !line.is_empty() && (pending.1 >= WARN || (pending.1 == INFO && about_gpu) || vulkan) {
            sink(line);
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub model: PathBuf,
    pub use_gpu: bool,
    pub beam_size: i32,
}

#[derive(Debug)]
pub enum Event {
    Loaded {
        seconds: f64,
    },
    LoadFailed(String),
    Finished {
        id: u64,
        result: Result<Transcript, String>,
    },
}

#[derive(Debug, Clone)]
pub struct Transcript {
    /// Whisper's words before vocabulary fixes and cleanup.
    pub raw: String,
    /// The text to insert.
    pub text: String,
    pub sections: usize,
    pub ready_on_release: usize,
    pub audio_seconds: f64,
    pub release_to_text: Duration,
}

enum Command {
    Load(Settings),
    Begin {
        id: u64,
        input_rate: u32,
        vocabulary: Arc<Vocabulary>,
        cancel: Arc<AtomicBool>,
    },
    Audio {
        id: u64,
        samples: Vec<f32>,
    },
    Finish {
        id: u64,
        released: Instant,
    },
}

/// A cheap handle to the worker. Clone it for the audio thread.
#[derive(Clone)]
pub struct Engine {
    commands: Sender<Command>,
}

impl Engine {
    pub fn start(events: impl Fn(Event) + Send + 'static) -> Self {
        let (commands, receiver) = channel();
        std::thread::Builder::new()
            .name("presswrite-speech".into())
            .spawn(move || run(receiver, events))
            .expect("start speech thread");
        Self { commands }
    }

    pub fn load(&self, settings: Settings) {
        let _ = self.commands.send(Command::Load(settings));
    }

    pub fn begin(
        &self,
        id: u64,
        input_rate: u32,
        vocabulary: Arc<Vocabulary>,
        cancel: Arc<AtomicBool>,
    ) {
        let _ = self.commands.send(Command::Begin {
            id,
            input_rate,
            vocabulary,
            cancel,
        });
    }

    /// Mono samples at the `input_rate` given to `begin`.
    pub fn audio(&self, id: u64, samples: Vec<f32>) {
        let _ = self.commands.send(Command::Audio { id, samples });
    }

    pub fn finish(&self, id: u64, released: Instant) {
        let _ = self.commands.send(Command::Finish { id, released });
    }
}

struct Take {
    id: u64,
    resampler: Resampler,
    segmenter: PauseSegmenter,
    vocabulary: Arc<Vocabulary>,
    cancel: Arc<AtomicBool>,
    accepted: usize,
    sections: Vec<(String, Instant)>,
    failure: Option<String>,
}

fn run(receiver: Receiver<Command>, events: impl Fn(Event)) {
    let mut transcriber: Option<Transcriber> = None;
    let mut load_error = String::from("The speech model hasn’t loaded yet.");
    let mut take: Option<Take> = None;
    let mut converted = Vec::new();

    for command in receiver {
        match command {
            Command::Load(settings) => {
                let started = Instant::now();
                transcriber = None; // Free the old model before loading another.
                match Transcriber::load(&settings) {
                    Ok(loaded) => {
                        transcriber = Some(loaded);
                        events(Event::Loaded {
                            seconds: started.elapsed().as_secs_f64(),
                        });
                    }
                    Err(error) => {
                        load_error = error.clone();
                        events(Event::LoadFailed(error));
                    }
                }
            }
            Command::Begin {
                id,
                input_rate,
                vocabulary,
                cancel,
            } => {
                take = Some(Take {
                    id,
                    resampler: Resampler::new(input_rate, SAMPLE_RATE as u32),
                    segmenter: PauseSegmenter::default(),
                    vocabulary,
                    cancel,
                    accepted: 0,
                    sections: Vec::new(),
                    failure: None,
                });
            }
            Command::Audio { id, samples } => {
                let Some(current) = take.as_mut().filter(|t| t.id == id) else {
                    continue;
                };
                if current.cancel.load(Ordering::Relaxed) || current.failure.is_some() {
                    continue;
                }
                converted.clear();
                current.resampler.process(&samples, &mut converted);
                accept(current, &converted, transcriber.as_mut(), &load_error);
            }
            Command::Finish { id, released } => {
                if take.as_ref().map(|t| t.id) != Some(id) {
                    continue;
                }
                let Some(mut current) = take.take() else {
                    continue;
                };
                if current.cancel.load(Ordering::Relaxed) {
                    continue;
                }
                converted.clear();
                current.resampler.flush(&mut converted);
                accept(&mut current, &converted, transcriber.as_mut(), &load_error);
                let tail = current.segmenter.finish();
                decode(&mut current, &tail, transcriber.as_mut(), &load_error);
                if current.cancel.load(Ordering::Relaxed) {
                    continue;
                }
                let result = match current.failure {
                    Some(error) => Err(error),
                    None => {
                        let raw = current
                            .sections
                            .iter()
                            .map(|(text, _)| text.as_str())
                            .collect::<Vec<_>>()
                            .join(" ");
                        let text = cleanup::light(&current.vocabulary.apply(&raw));
                        Ok(Transcript {
                            raw,
                            text,
                            sections: current.sections.len(),
                            ready_on_release: current
                                .sections
                                .iter()
                                .filter(|(_, at)| *at <= released)
                                .count(),
                            audio_seconds: current.accepted as f64 / SAMPLE_RATE as f64,
                            release_to_text: released.elapsed(),
                        })
                    }
                };
                events(Event::Finished { id, result });
            }
        }
    }
}

fn accept(
    take: &mut Take,
    samples: &[f32],
    transcriber: Option<&mut Transcriber>,
    load_error: &str,
) {
    let remaining = (MAX_SECONDS * SAMPLE_RATE).saturating_sub(take.accepted);
    let samples = &samples[..samples.len().min(remaining)];
    take.accepted += samples.len();
    let sections = take.segmenter.append(samples);
    let mut transcriber = transcriber;
    for section in sections {
        decode(take, &section, transcriber.as_deref_mut(), load_error);
    }
}

fn decode(take: &mut Take, audio: &[f32], transcriber: Option<&mut Transcriber>, load_error: &str) {
    if take.failure.is_some()
        || take.cancel.load(Ordering::Relaxed)
        || !segmenter::has_speech(audio)
    {
        return;
    }
    let Some(transcriber) = transcriber else {
        take.failure = Some(load_error.to_string());
        return;
    };
    match transcriber.transcribe(audio, &take.vocabulary.prompt, &take.cancel) {
        Ok(text) if !text.is_empty() => take.sections.push((text, Instant::now())),
        Ok(_) => {}
        Err(error) => take.failure = Some(error),
    }
}

/// Owns the loaded model. Used only on the speech thread.
pub struct Transcriber {
    _context: WhisperContext,
    state: WhisperState,
    threads: i32,
    beam_size: i32,
}

impl Transcriber {
    pub fn load(settings: &Settings) -> Result<Self, String> {
        if !settings.model.is_file() {
            return Err(format!("Model not found: {}", settings.model.display()));
        }
        let mut parameters = WhisperContextParameters::default();
        parameters.use_gpu(settings.use_gpu);
        // Faster on the GPU (whisper.cpp turns it on by default, whisper-rs
        // doesn't), but slower on the CPU.
        parameters.flash_attn(settings.use_gpu);
        let path = settings
            .model
            .to_str()
            .ok_or("The model path isn’t valid Unicode.")?;
        let context = WhisperContext::new_with_params(path, parameters)
            .map_err(|e| format!("Couldn’t load {}: {e}", settings.model.display()))?;
        let state = context
            .create_state()
            .map_err(|e| format!("Couldn’t prepare Whisper: {e}"))?;
        let cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        let mut transcriber = Self {
            _context: context,
            state,
            threads: (cores.saturating_sub(1)).clamp(1, 8) as i32,
            beam_size: settings.beam_size,
        };
        // The first GPU run prepares its compute pipelines, which can take a
        // moment. Do that now rather than on your first dictation.
        let warmup: Vec<f32> = (0..SAMPLE_RATE)
            .map(|i| ((i as f32) * 0.05).sin() * 0.01)
            .collect();
        let _ = transcriber.run(&warmup, "", &Arc::new(AtomicBool::new(false)));
        Ok(transcriber)
    }

    pub fn transcribe(
        &mut self,
        audio: &[f32],
        vocabulary: &str,
        cancel: &Arc<AtomicBool>,
    ) -> Result<String, String> {
        if cancel.load(Ordering::Relaxed) || !segmenter::has_speech(audio) {
            return Ok(String::new());
        }
        let prompt = if vocabulary.is_empty() {
            String::new()
        } else {
            format!("{vocabulary}.")
        };
        self.run(audio, &prompt, cancel)
    }

    fn run(
        &mut self,
        audio: &[f32],
        prompt: &str,
        cancel: &Arc<AtomicBool>,
    ) -> Result<String, String> {
        let strategy = if self.beam_size > 1 {
            SamplingStrategy::BeamSearch {
                beam_size: self.beam_size,
                patience: -1.0,
            }
        } else {
            SamplingStrategy::Greedy { best_of: 1 }
        };
        let mut params = FullParams::new(strategy);
        params.set_n_threads(self.threads);
        params.set_language(Some("en"));
        params.set_no_context(true);
        params.set_no_timestamps(true);
        params.set_suppress_nst(true);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        params.set_print_special(false);
        if !prompt.is_empty() {
            params.set_initial_prompt(prompt);
        }
        // whisper-rs 0.16's `set_abort_callback_safe` casts its user data to the
        // wrong type and aborts at random, so pass the flag directly instead.
        // SAFETY: `cancel` outlives this call to `full`, which is the only user.
        unsafe {
            params.set_abort_callback(Some(should_abort));
            params.set_abort_callback_user_data(Arc::as_ptr(cancel) as *mut std::ffi::c_void);
        }

        let status = self.state.full(params, audio);
        if cancel.load(Ordering::Relaxed) {
            return Ok(String::new());
        }
        status.map_err(|e| format!("Whisper couldn’t finish this recording: {e}"))?;
        Ok(self
            .state
            .as_iter()
            .filter_map(|segment| {
                segment
                    .to_str_lossy()
                    .ok()
                    .map(|text| text.trim().to_string())
            })
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(" "))
    }
}

unsafe extern "C" fn should_abort(flag: *mut std::ffi::c_void) -> bool {
    // SAFETY: the user data is the `AtomicBool` set in `Transcriber::run`.
    unsafe { (*(flag as *const AtomicBool)).load(Ordering::Relaxed) }
}
