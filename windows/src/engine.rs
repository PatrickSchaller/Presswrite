//! Speech recognition on one long-lived worker thread.
//!
//! The thread keeps the Whisper model loaded between dictations. While you
//! talk, it resamples microphone audio to 16 kHz and decodes completed
//! sections (see `segmenter`), so only the last few seconds are left when you
//! release. Ported from `Transcriber` and `TranscriptionSession` in
//! `Sources/Transcription.swift`.

use crate::cleanup;
use crate::natural;
use crate::resample::Resampler;
use crate::segmenter::{self, PauseSegmenter, SAMPLE_RATE};
use crate::vocabulary::Vocabulary;
use std::ffi::{CStr, c_char, c_void};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use transcribe_rs::onnx::Quantization;
use transcribe_rs::onnx::parakeet::{ParakeetModel, ParakeetParams, TimestampGranularity};
use transcribe_rs::vad::{SileroVad, Vad};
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
    /// Always encode Whisper's full 30-second window. For comparisons.
    pub full_window: bool,
    /// Silero's voice detection model. Without it, a loudness check decides
    /// whether there's speech, and silence isn't trimmed.
    pub vad: Option<PathBuf>,
    /// The natural cleanup helper and its model, to apply spoken
    /// self-corrections. None leaves them as said.
    pub cleanup: Option<(PathBuf, PathBuf)>,
}

#[derive(Debug)]
pub enum Event {
    Loaded {
        seconds: f64,
        /// Which engine and whether voice detection is on, for the log.
        summary: String,
    },
    LoadFailed(String),
    /// The words so far, while you talk: sections already decoded, and the
    /// rest up to your latest pause. For the overlay.
    Partial {
        id: u64,
        text: String,
    },
    Finished {
        id: u64,
        result: Result<Transcript, String>,
    },
}

#[derive(Debug, Clone)]
pub struct Transcript {
    /// The recognizer's words before vocabulary fixes and cleanup.
    pub raw: String,
    /// The text to insert.
    pub text: String,
    pub sections: usize,
    pub ready_on_release: usize,
    pub audio_seconds: f64,
    pub release_to_text: Duration,
    /// The last section had already been decoded for the preview during a
    /// pause before you let go, so nothing was left to decode.
    pub reused_preview: bool,
    /// Natural cleanup changed the text: a spoken correction was applied.
    pub polished: bool,
}

enum Command {
    Load(Settings),
    Begin {
        id: u64,
        input_rate: u32,
        vocabulary: Arc<Vocabulary>,
        cancel: Arc<AtomicBool>,
        preview: bool,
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

    /// Starts a take. With `preview`, `Event::Partial` reports the words so
    /// far while you talk.
    pub fn begin(
        &self,
        id: u64,
        input_rate: u32,
        vocabulary: Arc<Vocabulary>,
        cancel: Arc<AtomicBool>,
        preview: bool,
    ) {
        let _ = self.commands.send(Command::Begin {
            id,
            input_rate,
            vocabulary,
            cancel,
            preview,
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
    /// Samples handed to the recognizer so far: where the next section starts.
    decoded: usize,
    /// The end of the last section, decoded again with the next one.
    overlap: Vec<f32>,
    /// Whisper's text, one entry per section.
    texts: Vec<String>,
    /// Parakeet's words, joined across sections.
    words: Vec<Word>,
    /// When each section with speech was decoded, for the log.
    ready: Vec<Instant>,
    failure: Option<String>,
    /// Report the words so far with `Event::Partial`.
    previews: bool,
    /// The audio since the last cut, decoded during a pause for the preview.
    /// If you let go without saying more, it's the last section, already done.
    preview: Option<Preview>,
    /// The current pause already has its preview.
    previewed_pause: bool,
    /// What the overlay shows for the audio since the last cut: the pause
    /// preview's words, then the latest words decoded while you talk.
    live: Option<Live>,
    /// How much of the audio since the last cut `live` has heard.
    live_end: usize,
    /// When `live` last caught up while you talked.
    live_at: Option<Instant>,
    /// The last section with words came from the preview.
    reused: bool,
}

struct Preview {
    prepared: Prepared,
    result: Recognized,
}

/// Words for the overlay, timed from the start of the take. They cover the
/// take from `from` seconds on.
struct Live {
    from: f32,
    words: Vec<Word>,
}

fn seconds(samples: usize) -> f32 {
    samples as f32 / SAMPLE_RATE as f32
}

impl Take {
    /// The text so far, including the preview, with vocabulary fixes and cleanup.
    fn text(&self) -> String {
        let mut words = self.words.clone();
        if let Some(live) = &self.live {
            join(&mut words, live.words.clone(), live.from, seconds(self.decoded));
        }
        cleanup::light(&self.vocabulary.apply(&raw_text(&self.texts, &words)))
    }
}

/// Whisper's sections, or Parakeet's words, as one string.
fn raw_text(texts: &[String], words: &[Word]) -> String {
    texts
        .iter()
        .map(String::as_str)
        .chain(words.iter().map(|word| word.text.as_str()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Adds a section's text or words. The section starts `start` samples into
/// the take, and `overlap` samples of the previous one were decoded with it.
/// Returns false if it held nothing.
fn add(
    texts: &mut Vec<String>,
    words: &mut Vec<Word>,
    recognized: Recognized,
    start: usize,
    overlap: usize,
) -> bool {
    match recognized {
        Recognized::Text(text) if !text.is_empty() => {
            texts.push(text);
            true
        }
        Recognized::Words(new) if !new.is_empty() => {
            let (from, to) = (seconds(start - overlap), seconds(start));
            let new = new.into_iter().map(|word| Word {
                start: word.start + from,
                ..word
            });
            join(words, new, from, to);
            true
        }
        _ => false,
    }
}

/// How long you pause before the preview catches up with you. If you let go
/// without saying more, the preview's decode is the last section.
const PREVIEW_PAUSE: f32 = 0.3;
/// While you talk, the overlay catches up after each second of new audio...
const LIVE_EVERY: usize = SAMPLE_RATE;
/// ...decoding only the latest five seconds, so an update takes a fraction
/// of a second and never holds up your release for long. Each overlaps the
/// last by four seconds, enough to join them where you took a breath.
const LIVE_WINDOW: usize = SAMPLE_RATE * 5;
/// A window's first and last words are heard without what's around them, so
/// they can come out wrong: the join stays this far from its start...
const LIVE_CONTEXT: f32 = 1.5;
/// ...and words starting this close to its end wait for the next update.
const LIVE_EDGE: f32 = 0.4;
/// At most one update a second, even when audio arrives faster than you
/// speak (a file, or catching up after a slow moment).
const LIVE_PACE: std::time::Duration = std::time::Duration::from_secs(1);
/// The longest stretch decoded for a preview, so one can't hold up your
/// release for long.
const PREVIEW_LIMIT: usize = SAMPLE_RATE * 15;

/// Seconds of the previous section that Parakeet decodes again with the next
/// one. Decoded alone, a section ends with a period and the next starts with
/// a capital, even where you only paused mid-sentence.
const OVERLAP: usize = SAMPLE_RATE * 4;

/// A word Parakeet heard, timed in seconds from the start of the take (or,
/// fresh from the recognizer, from the start of the audio it was given).
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    text: String,
    start: f32,
}

/// What a recognizer returns for a section.
#[derive(Clone)]
pub enum Recognized {
    /// Whisper's text.
    Text(String),
    /// Parakeet's words with their times, so sections can be joined.
    Words(Vec<Word>),
}

fn run(receiver: Receiver<Command>, events: impl Fn(Event)) {
    let mut transcriber: Option<Transcriber> = None;
    let mut load_error = String::from("The speech model hasn’t loaded yet.");
    let mut take: Option<Take> = None;
    let mut converted = Vec::new();
    let mut editor: Option<natural::Worker> = None;

    loop {
        let command = match receiver.recv_timeout(natural::IDLE) {
            Ok(command) => command,
            Err(RecvTimeoutError::Timeout) => {
                // Unused for a while: free the cleanup model's memory.
                if let Some(editor) = editor.as_mut() {
                    editor.shutdown();
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };
        match command {
            Command::Load(settings) => {
                editor = settings
                    .cleanup
                    .clone()
                    .map(|(helper, model)| natural::Worker::new(helper, model));
                let started = Instant::now();
                transcriber = None; // Free the old model before loading another.
                match Transcriber::load(&settings) {
                    Ok((loaded, summary)) => {
                        transcriber = Some(loaded);
                        events(Event::Loaded {
                            seconds: started.elapsed().as_secs_f64(),
                            summary,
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
                preview,
            } => {
                // Load the cleanup model while you talk, so it's ready when you let go.
                if let Some(editor) = editor.as_mut() {
                    editor.warm();
                }
                take = Some(Take {
                    id,
                    resampler: Resampler::new(input_rate, SAMPLE_RATE as u32),
                    segmenter: transcriber
                        .as_ref()
                        .map_or_else(PauseSegmenter::default, Transcriber::segmenter),
                    vocabulary,
                    cancel,
                    accepted: 0,
                    decoded: 0,
                    overlap: Vec::new(),
                    texts: Vec::new(),
                    words: Vec::new(),
                    ready: Vec::new(),
                    failure: None,
                    previews: preview,
                    preview: None,
                    previewed_pause: false,
                    live: None,
                    live_end: 0,
                    live_at: None,
                    reused: false,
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
                let mut changed = accept(current, &converted, transcriber.as_mut(), &load_error);
                if current.previews
                    && let Some(transcriber) = transcriber.as_mut()
                {
                    changed |= preview(current, transcriber);
                }
                if changed && current.previews {
                    events(Event::Partial {
                        id,
                        text: current.text(),
                    });
                }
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
                        let raw = raw_text(&current.texts, &current.words);
                        let light = cleanup::light(&current.vocabulary.apply(&raw));
                        let text = match editor.as_mut() {
                            Some(editor) if natural::needs_model(&light) => {
                                natural::polish(&light, |prompt, deadline| {
                                    editor.complete(prompt, deadline)
                                })
                            }
                            _ => light.clone(),
                        };
                        let polished = text != light;
                        Ok(Transcript {
                            raw,
                            text,
                            sections: current.ready.len(),
                            ready_on_release: current
                                .ready
                                .iter()
                                .filter(|at| **at <= released)
                                .count(),
                            audio_seconds: current.accepted as f64 / SAMPLE_RATE as f64,
                            release_to_text: released.elapsed(),
                            reused_preview: current.reused,
                            polished,
                        })
                    }
                };
                events(Event::Finished { id, result });
            }
        }
    }
}

/// Takes new audio and decodes any sections it completes. Returns true if
/// that added words.
fn accept(
    take: &mut Take,
    samples: &[f32],
    transcriber: Option<&mut Transcriber>,
    load_error: &str,
) -> bool {
    let remaining = (MAX_SECONDS * SAMPLE_RATE).saturating_sub(take.accepted);
    let samples = &samples[..samples.len().min(remaining)];
    take.accepted += samples.len();
    let sections = take.segmenter.append(samples);
    let mut transcriber = transcriber;
    let before = take.ready.len();
    for section in sections {
        decode(take, &section, transcriber.as_deref_mut(), load_error);
    }
    take.ready.len() > before
}

/// Recognizes a section and adds its words to the take, reusing the
/// preview's decode when you said nothing more after it.
fn decode(
    take: &mut Take,
    audio: &[f32],
    transcriber: Option<&mut Transcriber>,
    load_error: &str,
) {
    let start = take.decoded;
    take.decoded += audio.len();
    let tail = audio[audio.len().saturating_sub(OVERLAP)..].to_vec();
    let overlap = std::mem::replace(&mut take.overlap, tail);
    // A preview covers the audio since the last cut; after this one it's stale.
    let preview = take.preview.take();
    take.previewed_pause = false;
    take.live = None;
    take.live_end = 0;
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
    let mut reused = false;
    let recognized = match transcriber.prepare(&overlap, audio) {
        Ok(None) => return,
        Ok(Some(prepared)) => match preview {
            Some(preview) if prepared.same_speech(&preview.prepared) => {
                reused = true;
                Ok(preview.result)
            }
            _ => transcriber.recognize(&prepared, &take.vocabulary.prompt, &take.cancel),
        },
        Err(error) => Err(error),
    };
    match recognized {
        Ok(recognized) => {
            if add(
                &mut take.texts,
                &mut take.words,
                recognized,
                start,
                overlap.len(),
            ) {
                take.ready.push(Instant::now());
                take.reused = reused;
            }
        }
        Err(error) => take.failure = Some(error),
    }
}

/// Catches the overlay up with you: once per pause, the audio since the last
/// cut, kept to reuse if you let go; while you talk, the latest few seconds.
/// Returns true if there are new words to show.
fn preview(take: &mut Take, transcriber: &mut Transcriber) -> bool {
    if !transcriber.previews() || take.failure.is_some() || take.cancel.load(Ordering::Relaxed) {
        return false;
    }
    if take.segmenter.quiet_seconds() >= PREVIEW_PAUSE {
        if take.previewed_pause {
            return false;
        }
        take.previewed_pause = true;
        return pause_preview(take, transcriber);
    }
    take.previewed_pause = false;
    if take.segmenter.pending().len() < take.live_end + LIVE_EVERY
        || take.live_at.is_some_and(|at| at.elapsed() < LIVE_PACE)
    {
        return false;
    }
    take.live_at = Some(Instant::now());
    live_preview(take, transcriber)
}

/// Decodes everything since the last cut, as the last section would be.
fn pause_preview(take: &mut Take, transcriber: &mut Transcriber) -> bool {
    let pending = take.segmenter.pending();
    if pending.len() > PREVIEW_LIMIT || !segmenter::has_speech(pending) {
        return false;
    }
    let end = pending.len();
    let Ok(Some(prepared)) = transcriber.prepare(&take.overlap, pending) else {
        return false;
    };
    let Ok(result) = transcriber.recognize(&prepared, &take.vocabulary.prompt, &take.cancel)
    else {
        return false;
    };
    if let Recognized::Words(words) = &result {
        // Timed from the start of what was decoded: the overlap, then the new audio.
        let from = seconds(take.decoded - take.overlap.len());
        let words = words
            .iter()
            .map(|word| Word {
                start: word.start + from,
                ..word.clone()
            })
            .collect();
        take.live = Some(Live { from, words });
        take.live_end = end;
    }
    take.preview = Some(Preview { prepared, result });
    true
}

/// Decodes the latest few seconds and joins them to the words shown so far.
fn live_preview(take: &mut Take, transcriber: &mut Transcriber) -> bool {
    let pending = take.segmenter.pending();
    let end = pending.len();
    let start = end.saturating_sub(LIVE_WINDOW);
    let previous = std::mem::replace(&mut take.live_end, end);
    if !segmenter::has_speech(&pending[start..]) {
        return false;
    }
    let Ok(Some(prepared)) = transcriber.prepare(&[], &pending[start..]) else {
        return false;
    };
    let Ok(Recognized::Words(words)) =
        transcriber.recognize(&prepared, &take.vocabulary.prompt, &take.cancel)
    else {
        return false;
    };
    let at = seconds(take.decoded + start);
    let edge = seconds(take.decoded + end) - LIVE_EDGE;
    let words = words
        .into_iter()
        .map(|word| Word {
            start: word.start + at,
            ..word
        })
        .filter(|word| word.start < edge);
    match &mut take.live {
        Some(live) if start > 0 => join(
            &mut live.words,
            words,
            at + LIVE_CONTEXT,
            seconds(take.decoded + previous) - LIVE_EDGE,
        ),
        _ => {
            take.live = Some(Live {
                from: at,
                words: words.collect(),
            })
        }
    }
    true
}

/// Adds a section's words to the take's. `new` was decoded from `from` on,
/// and the take's words reach `to`, so both decodes cover `from..to`. Each
/// keeps its words on its own side of the longest pause in the middle of
/// that stretch, so every word near the join was heard with context on both
/// sides.
fn join(words: &mut Vec<Word>, new: impl IntoIterator<Item = Word>, from: f32, to: f32) {
    let seam = seam(words, from, to);
    words.retain(|word| word.start < seam);
    words.extend(new.into_iter().filter(|word| word.start >= seam));
}

/// Where to switch from one decode to the other: just before the word that
/// follows the longest gap between word starts, at least a second inside
/// both ends of the overlap. Word end times aren't reliable (each runs up to
/// the next word), so gaps are measured between starts.
fn seam(words: &[Word], from: f32, to: f32) -> f32 {
    let margin = ((to - from) / 4.0).min(1.0);
    let inside = (from + margin)..=(to - margin);
    words
        .windows(2)
        .filter(|pair| inside.contains(&pair[1].start))
        .max_by(|a, b| (a[1].start - a[0].start).total_cmp(&(b[1].start - b[0].start)))
        .map(|pair| pair[1].start - ((pair[1].start - pair[0].start) / 2.0).min(0.2))
        .unwrap_or((from + to) / 2.0)
}

/// Speech probability that counts as speech. Lower than Silero's usual 0.5,
/// so quiet word endings aren't trimmed off.
const VAD_THRESHOLD: f32 = 0.3;
/// Silero v4 takes 30 ms frames at 16 kHz.
const VAD_FRAME: usize = 480;

/// Owns the loaded models. Used only on the speech thread.
pub struct Transcriber {
    recognizer: Recognizer,
    /// Silero voice detection, when its model file is there.
    vad: Option<SileroVad>,
}

enum Recognizer {
    Whisper(Box<Whisper>),
    Parakeet(Box<ParakeetModel>),
}

impl Transcriber {
    /// Loads a Parakeet model from a folder or a Whisper model from a file.
    /// Also returns a summary for the log.
    pub fn load(settings: &Settings) -> Result<(Self, String), String> {
        let model = &settings.model;
        let (recognizer, mut summary) = if model.is_dir() {
            let parakeet = ParakeetModel::load(model, &Quantization::Int8)
                .map_err(|e| format!("Couldn’t load {}: {e}", model.display()))?;
            (
                Recognizer::Parakeet(Box::new(parakeet)),
                "Parakeet on the CPU".to_string(),
            )
        } else if model.is_file() {
            #[cfg(all(windows, feature = "vulkan"))]
            if vulkan_missing() {
                return Err(
                    "Whisper models need vulkan-1.dll, which your graphics driver installs, \
                     and this PC doesn't have it. Use the Parakeet model \
                     (model = \"parakeet-tdt-0.6b-v2-int8\"), or install your graphics driver."
                        .into(),
                );
            }
            (
                Recognizer::Whisper(Box::new(Whisper::load(settings)?)),
                "Whisper".to_string(),
            )
        } else {
            return Err(format!("Model not found: {}", model.display()));
        };
        let vad = match &settings.vad {
            Some(path) if path.is_file() => match SileroVad::new(path, VAD_THRESHOLD) {
                Ok(vad) => {
                    summary += " · voice detection on";
                    Some(vad)
                }
                Err(e) => {
                    summary += &format!(" · voice detection off: {e}");
                    None
                }
            },
            Some(path) => {
                summary += &format!(" · voice detection off, {} is missing", path.display());
                None
            }
            None => {
                summary += " · voice detection off";
                None
            }
        };
        let mut transcriber = Self { recognizer, vad };
        // The first run allocates buffers and, on a GPU, prepares its compute
        // pipelines. Do that now rather than on your first dictation.
        let warmup: Vec<f32> = (0..SAMPLE_RATE)
            .map(|i| ((i as f32) * 0.05).sin() * 0.01)
            .collect();
        if let Some(vad) = transcriber.vad.as_mut() {
            let _ = speech_span(vad, &warmup);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let _ = match &mut transcriber.recognizer {
            Recognizer::Whisper(whisper) => whisper.transcribe(&warmup, "", &cancel).map(|_| ()),
            Recognizer::Parakeet(parakeet) => parakeet_words(parakeet, &warmup).map(|_| ()),
        };
        Ok((transcriber, summary))
    }

    /// How to cut a long dictation into sections decoded while you talk.
    /// Whatever hasn't been decoded when you let go is what you wait for, so
    /// shorter sections mean faster text. Parakeet decodes each section with
    /// the end of the previous one and joins them at a pause (see `join`), so
    /// a cut mid-sentence doesn't add a period. After 8 seconds it cuts at the
    /// next pause, which leaves about a second of decoding after a long take.
    fn segmenter(&self) -> PauseSegmenter {
        match self.recognizer {
            Recognizer::Whisper(_) => PauseSegmenter::default(),
            Recognizer::Parakeet(_) => PauseSegmenter::new(8, 30),
        }
    }

    /// Whether decoding the audio so far at each pause is cheap enough for a
    /// preview. Whisper on a CPU takes seconds, which would hold up your release.
    fn previews(&self) -> bool {
        matches!(self.recognizer, Recognizer::Parakeet(_))
    }

    /// What the recognizer is given for a section, or None if it has no
    /// speech. `overlap` is the end of the previous section: Parakeet decodes
    /// it again so the two can be joined. Whisper ignores it.
    pub fn prepare(
        &mut self,
        overlap: &[f32],
        audio: &[f32],
    ) -> Result<Option<Prepared>, String> {
        // Only the part with speech, so silence costs nothing and can't be
        // misheard as words. Speech in the overlap belongs to the previous
        // section, so only the new audio counts.
        let (span, speech) = match self.vad.as_mut() {
            Some(vad) => match speech_span(vad, audio)? {
                Some((span, speech)) => (span, Some(speech)),
                None => return Ok(None),
            },
            None if segmenter::has_speech(audio) => (0..audio.len(), None),
            None => return Ok(None),
        };
        Ok(Some(match self.recognizer {
            Recognizer::Whisper(_) => Prepared {
                samples: audio[span].to_vec(),
                shift: 0.0,
                speech,
            },
            // Leading silence is trimmed only for a first section.
            Recognizer::Parakeet(_) if overlap.is_empty() => Prepared {
                shift: span.start as f32 / SAMPLE_RATE as f32,
                samples: audio[span].to_vec(),
                speech,
            },
            Recognizer::Parakeet(_) => Prepared {
                samples: [overlap, &audio[..span.end]].concat(),
                shift: 0.0,
                speech,
            },
        }))
    }

    /// Recognizes prepared audio. Parakeet's words are timed from the start
    /// of the audio given to `prepare`, overlap included.
    pub fn recognize(
        &mut self,
        prepared: &Prepared,
        vocabulary: &str,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Recognized, String> {
        if cancel.load(Ordering::Relaxed) {
            return Ok(Recognized::Text(String::new()));
        }
        match &mut self.recognizer {
            Recognizer::Whisper(whisper) => whisper
                .transcribe(&prepared.samples, vocabulary, cancel)
                .map(Recognized::Text),
            Recognizer::Parakeet(parakeet) => Ok(Recognized::Words(
                parakeet_words(parakeet, &prepared.samples)?
                    .into_iter()
                    .map(|word| Word {
                        start: word.start + prepared.shift,
                        ..word
                    })
                    .collect(),
            )),
        }
    }
}

/// A section's audio, ready for the recognizer.
pub struct Prepared {
    samples: Vec<f32>,
    /// Seconds of leading silence trimmed off, added back to word times.
    shift: f32,
    /// Where voice detection heard speech, in the audio given to `prepare`,
    /// without the margin after it. None without voice detection.
    speech: Option<std::ops::Range<usize>>,
}

impl Prepared {
    /// Both hold the same speech, so they decode to the same words: `self`
    /// is the same audio as `earlier`, with more or less of the silence after
    /// it. Voice detection gives the same answers for the same audio, so the
    /// same speech means nobody spoke in the added part. The margin after the
    /// last word may differ, but it holds no words.
    fn same_speech(&self, earlier: &Prepared) -> bool {
        match (&self.speech, &earlier.speech) {
            (Some(now), Some(then)) => {
                // A cut partway into the pause ends sooner, a later release
                // later; either way only silence differs.
                let shared = self.samples.len().min(earlier.samples.len());
                now == then && self.samples[..shared] == earlier.samples[..shared]
            }
            _ => self.samples == earlier.samples,
        }
    }
}

/// Parakeet's words with their start times. Parakeet takes no spelling
/// hints; the vocabulary's "heard -> correct" fixes still apply afterwards.
fn parakeet_words(parakeet: &mut ParakeetModel, samples: &[f32]) -> Result<Vec<Word>, String> {
    let words = ParakeetParams {
        timestamp_granularity: Some(TimestampGranularity::Word),
        ..Default::default()
    };
    let result = parakeet
        .transcribe_with(samples, &words)
        .map_err(|e| format!("Parakeet couldn’t finish this recording: {e}"))?;
    Ok(result
        .segments
        .unwrap_or_default()
        .into_iter()
        .map(|word| Word {
            text: word.text.trim().to_string(),
            start: word.start,
        })
        .filter(|word| !word.text.is_empty())
        .collect())
}

/// The stretch of `audio` with speech in it plus a little margin, and the
/// speech alone, or None when Silero hears no speech at all: silence, a fan,
/// a click.
type Spans = (std::ops::Range<usize>, std::ops::Range<usize>);

fn speech_span(vad: &mut SileroVad, audio: &[f32]) -> Result<Option<Spans>, String> {
    vad.reset();
    let (mut first, mut last, mut frames) = (None, 0, 0);
    for (index, frame) in audio.chunks_exact(VAD_FRAME).enumerate() {
        if vad
            .is_speech(frame)
            .map_err(|e| format!("Voice detection failed: {e}"))?
        {
            first.get_or_insert(index);
            last = index;
            frames += 1;
        }
    }
    // A frame or two is a click or a breath, not a word.
    let Some(first) = first.filter(|_| frames >= 3) else {
        return Ok(None);
    };
    let speech = first * VAD_FRAME..(last + 1) * VAD_FRAME;
    let start = speech.start.saturating_sub(SAMPLE_RATE * 3 / 10);
    let end = (speech.end + SAMPLE_RATE / 2).min(audio.len());
    Ok(Some((start..end, speech)))
}

/// Whisper through whisper.cpp, on the GPU when this build and the PC have one.
struct Whisper {
    _context: WhisperContext,
    state: WhisperState,
    /// The model's full encoder window, 1500 steps of 20 ms.
    audio_ctx: i32,
    full_window: bool,
    threads: i32,
    beam_size: i32,
}

impl Whisper {
    fn load(settings: &Settings) -> Result<Self, String> {
        let mut parameters = WhisperContextParameters::default();
        parameters.use_gpu(settings.use_gpu);
        parameters.gpu_device(preferred_gpu());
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
        Ok(Self {
            audio_ctx: context.model_n_audio_ctx(),
            full_window: settings.full_window,
            _context: context,
            state,
            threads: (cores.saturating_sub(1)).clamp(1, 8) as i32,
            beam_size: settings.beam_size,
        })
    }

    fn transcribe(
        &mut self,
        audio: &[f32],
        vocabulary: &str,
        cancel: &Arc<AtomicBool>,
    ) -> Result<String, String> {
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
        // Whisper always encodes a 30-second window, so a 3-second phrase
        // costs as much as 30 seconds of audio. Like the Mac app, encode only
        // the audio plus padding (encoder steps are 20 ms), rounded up to a
        // multiple of 32 steps for the GPU backends. The Mac pads 2 seconds;
        // with the large model and beam search that often repeated the
        // sentence, and 4 seconds didn't in testing.
        if self.full_window || audio.len() > SAMPLE_RATE * 20 {
            return self.decode(audio, prompt, cancel, None);
        }
        let steps = audio.len().div_ceil(320);
        let window = ((steps + 200).div_ceil(32) * 32) as i32;
        let text = self.decode(audio, prompt, cancel, Some(window.min(self.audio_ctx)))?;
        // A shortened window occasionally makes Whisper say a sentence twice.
        // The full window gets those right, so pay for it only then.
        if repeats_itself(&text) && !cancel.load(Ordering::Relaxed) {
            return self.decode(audio, prompt, cancel, None);
        }
        Ok(text)
    }

    fn decode(
        &mut self,
        audio: &[f32],
        prompt: &str,
        cancel: &Arc<AtomicBool>,
        window: Option<i32>,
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
        if let Some(window) = window {
            params.set_audio_ctx(window);
        }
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

/// The GPU build delay-loads vulkan-1.dll (see `build.rs`), so a PC without
/// it can still run Parakeet. whisper.cpp would crash on its first Vulkan call
/// without it, so check before loading a Whisper model.
#[cfg(all(windows, feature = "vulkan"))]
fn vulkan_missing() -> bool {
    let name: Vec<u16> = "vulkan-1.dll\0".encode_utf16().collect();
    unsafe { windows_sys::Win32::System::LibraryLoader::LoadLibraryW(name.as_ptr()).is_null() }
}

/// whisper.cpp uses the first GPU it finds, which on a laptop with both can
/// be the integrated one. Returns the index of a separate graphics card when
/// there is one, counted the way whisper.cpp counts GPUs.
fn preferred_gpu() -> i32 {
    use whisper_rs::whisper_rs_sys as sys;
    let mut index = 0;
    unsafe {
        for i in 0..sys::ggml_backend_dev_count() {
            match sys::ggml_backend_dev_type(sys::ggml_backend_dev_get(i)) {
                sys::ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_GPU => return index,
                sys::ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_IGPU => index += 1,
                _ => {}
            }
        }
    }
    0
}

/// True when two sentences in a row are the same, like "Ask not. Ask not."
fn repeats_itself(text: &str) -> bool {
    let sentences: Vec<String> = text
        .split(['.', '!', '?'])
        .map(|sentence| {
            sentence
                .chars()
                .filter(|c| c.is_alphanumeric() || c.is_whitespace())
                .collect::<String>()
                .to_lowercase()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|sentence| !sentence.is_empty())
        .collect();
    sentences.windows(2).any(|pair| pair[0] == pair[1])
}

unsafe extern "C" fn should_abort(flag: *mut std::ffi::c_void) -> bool {
    // SAFETY: the user data is the `AtomicBool` set in `Transcriber::run`.
    unsafe { (*(flag as *const AtomicBool)).load(Ordering::Relaxed) }
}

#[cfg(test)]
mod tests {
    use super::{Prepared, Word, join, repeats_itself};

    fn prepared(samples: Vec<f32>, speech: Option<std::ops::Range<usize>>) -> Prepared {
        Prepared {
            samples,
            shift: 0.0,
            speech,
        }
    }

    #[test]
    fn reuses_a_preview_only_when_nothing_was_said_after_it() {
        let speech = vec![0.1f32; 100];
        let preview = prepared(speech.clone(), Some(10..60));
        // Let go after more silence: same speech, a longer margin.
        let silence = [speech.clone(), vec![0.0; 50]].concat();
        assert!(prepared(silence.clone(), Some(10..60)).same_speech(&preview));
        // Cut partway into the pause, before the preview's end.
        assert!(prepared(speech[..80].to_vec(), Some(10..60)).same_speech(&preview));
        // You spoke again.
        assert!(!prepared(silence.clone(), Some(10..130)).same_speech(&preview));
        // Different audio, as after a cut changed the overlap.
        let mut other = silence;
        other[5] = 0.2;
        assert!(!prepared(other, Some(10..60)).same_speech(&preview));
        // Without voice detection, only the very same audio counts.
        let plain = prepared(speech.clone(), None);
        assert!(prepared(speech.clone(), None).same_speech(&plain));
        assert!(!prepared([speech, vec![0.0; 5]].concat(), None).same_speech(&plain));
    }

    fn words(timed: &[(&str, f32)]) -> Vec<Word> {
        timed
            .iter()
            .map(|&(text, start)| Word {
                text: text.into(),
                start,
            })
            .collect()
    }

    fn text(words: &[Word]) -> String {
        words
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn joins_sections_at_the_pause_in_the_overlap() {
        // The first section ends at 20 s, so its decode ended the sentence there.
        let mut take = words(&[
            ("We", 15.0),
            ("should", 15.4),
            ("go", 16.0),
            ("to", 17.6),
            ("the", 18.0),
            ("store.", 18.4),
        ]);
        // The next decode starts 4 s back. Its first word had nothing before it,
        // but its version of "store" heard what came next.
        let next = words(&[
            ("Go", 16.0),
            ("to", 17.6),
            ("the", 18.0),
            ("store", 18.4),
            ("and", 20.3),
            ("buy", 20.6),
            ("milk.", 21.0),
        ]);
        join(&mut take, next, 16.0, 20.0);
        assert_eq!(text(&take), "We should go to the store and buy milk.");
    }

    #[test]
    fn first_section_keeps_every_word() {
        let mut take = Vec::new();
        join(
            &mut take,
            words(&[("Hello", 0.3), ("there.", 0.7)]),
            0.0,
            0.0,
        );
        assert_eq!(text(&take), "Hello there.");
    }

    #[test]
    fn silent_overlap_keeps_both_sides() {
        let mut take = words(&[("Done.", 10.0)]);
        join(
            &mut take,
            words(&[("Next", 21.0), ("thing.", 21.4)]),
            16.0,
            20.0,
        );
        assert_eq!(text(&take), "Done. Next thing.");
    }

    #[test]
    fn finds_a_repeated_sentence() {
        assert!(repeats_itself("Ask not. Ask not. Ask not."));
        assert!(repeats_itself(
            "He just keeps wanting a motorcycle. He just keeps wanting a motorcycle."
        ));
        assert!(repeats_itself(
            "Do it for you. Ask what you can do! ask what you can do."
        ));
    }

    #[test]
    fn ignores_different_sentences() {
        assert!(!repeats_itself("Ask not what your country can do for you."));
        assert!(!repeats_itself("Ask not. Ask what you can do."));
        assert!(!repeats_itself(""));
    }
}
