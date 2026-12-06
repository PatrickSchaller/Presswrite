//! Runs a WAV file through the same speech engine as the app.
//!
//!   presswrite-transcribe recording.wav [--model PATH] [--cpu] [--beam N] [--full-window] [--no-vad] [--raw] [--realtime] [--pause SECONDS] [--no-preview]
//!
//! `--realtime` feeds the audio at speaking pace, like the microphone, and
//! reports how many sections were already decoded when "you let go".
//! `--pause` adds that much silence before letting go, as when you finish a
//! sentence and then release the shortcut. The live preview's text goes to
//! stderr; `--no-preview` turns it off.
//! `--full-window` turns off Whisper's shortened window for short phrases, and
//! `--no-vad` turns off Silero voice detection, to compare.
//! `--clean-up` applies spoken corrections with the natural cleanup model.
//! `--polish TEXT` runs only that cleanup on TEXT, without a WAV file.
//! Whisper's own log, including whether it found the GPU, goes to stderr.

use presswrite::config::{DEFAULT_MODEL, VAD_MODEL, cleanup_files, resolve_model};
use presswrite::engine::{Engine, Event, Settings};
use presswrite::vocabulary::{DEFAULTS, Vocabulary};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

fn main() {
    if let Err(message) = run() {
        eprintln!("{message}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let mut wav: Option<PathBuf> = None;
    let mut model: Option<PathBuf> = None;
    let (mut use_gpu, mut beam_size, mut raw, mut realtime) = (true, 5, false, false);
    let (mut full_window, mut vad, mut preview) = (false, true, true);
    let mut pause = 0.0f64;
    let (mut clean_up, mut polish) = (false, None::<String>);
    let mut vocabulary = DEFAULTS.to_string();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--model" => model = args.next().map(PathBuf::from),
            "--cpu" => use_gpu = false,
            "--beam" => {
                beam_size = args
                    .next()
                    .and_then(|n| n.parse().ok())
                    .ok_or("--beam needs a number")?
            }
            "--vocabulary" => vocabulary = args.next().unwrap_or_default(),
            "--raw" => raw = true,
            "--realtime" => realtime = true,
            "--full-window" => full_window = true,
            "--no-vad" => vad = false,
            "--no-preview" => preview = false,
            "--clean-up" => clean_up = true,
            "--polish" => polish = Some(args.next().ok_or("--polish needs text")?),
            "--pause" => {
                pause = args
                    .next()
                    .and_then(|n| n.parse().ok())
                    .ok_or("--pause needs a number of seconds")?
            }
            "-h" | "--help" => {
                println!(
                    "presswrite-transcribe <file.wav> [--model PATH] [--cpu] [--beam N] [--full-window] [--no-vad] [--vocabulary TEXT] [--raw] [--realtime] [--pause SECONDS] [--no-preview] [--clean-up]
       presswrite-transcribe --polish TEXT"
                );
                return Ok(());
            }
            _ if wav.is_none() && !arg.starts_with("--") => wav = Some(PathBuf::from(arg)),
            _ => return Err(format!("Unknown argument {arg}. Try --help.")),
        }
    }
    let app_folder = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_default();
    if let Some(text) = polish {
        return polish_text(&text, &app_folder);
    }
    let wav = wav.ok_or("Pass a WAV file. Try --help.")?;
    let model = model.unwrap_or_else(|| resolve_model(DEFAULT_MODEL, &app_folder));

    let (samples, rate) = read_wav(&wav)?;
    // Only whisper.cpp's warnings and its GPU lines, instead of every detail.
    presswrite::engine::route_native_logs(|line| eprintln!("whisper: {line}"));
    let (events, received) = channel();
    let engine = Engine::start(move |event| {
        let _ = events.send(event);
    });
    engine.load(Settings {
        model,
        use_gpu,
        beam_size,
        full_window,
        vad: vad.then(|| app_folder.join("models").join(VAD_MODEL)),
        cleanup: clean_up.then(|| cleanup_files(&app_folder)),
    });
    match received.recv().map_err(|e| e.to_string())? {
        Event::Loaded { seconds, summary } => {
            eprintln!("Model ready in {seconds:.2} s · {summary}")
        }
        Event::LoadFailed(error) => return Err(error),
        _ => unreachable!(),
    }

    engine.begin(
        1,
        rate,
        Arc::new(Vocabulary::new(&vocabulary)),
        Arc::new(AtomicBool::new(false)),
        preview,
    );
    let chunk = (rate / 10) as usize; // 100 ms, like a microphone buffer
    let mut samples = samples;
    samples.resize(samples.len() + (pause * rate as f64) as usize, 0.0);
    let started = Instant::now();
    for (index, piece) in samples.chunks(chunk).enumerate() {
        if realtime {
            let due = started + Duration::from_secs_f64((index * chunk) as f64 / rate as f64);
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
        }
        engine.audio(1, piece.to_vec());
    }
    engine.finish(1, Instant::now());
    let transcript = loop {
        match received.recv().map_err(|e| e.to_string())? {
            Event::Partial { text, .. } => eprintln!("preview: {text}"),
            Event::Finished { result, .. } => break result?,
            _ => return Err("Unexpected engine event".into()),
        }
    };
    println!(
        "{}",
        if raw {
            &transcript.raw
        } else {
            &transcript.text
        }
    );
    eprintln!(
        "{:.1} s of audio · {}/{} sections ready on release · {:.2} s from release to text{}",
        transcript.audio_seconds,
        transcript.ready_on_release,
        transcript.sections,
        transcript.release_to_text.as_secs_f64(),
        if transcript.reused_preview {
            " · preview reused"
        } else {
            ""
        }
    );
    if transcript.polished {
        eprintln!("cleaned up a spoken correction");
    }
    Ok(())
}

/// Natural cleanup alone: prints the cleaned-up text, and on stderr how long
/// loading the model and the cleanup took.
fn polish_text(text: &str, app_folder: &std::path::Path) -> Result<(), String> {
    let (helper, model) = cleanup_files(app_folder);
    for file in [&helper, &model] {
        if !file.is_file() {
            return Err(format!("Natural cleanup needs {}", file.display()));
        }
    }
    let light = presswrite::cleanup::light(text);
    let mut worker = presswrite::natural::Worker::new(helper, model);
    let started = Instant::now();
    // Load the model first, so the timing below is what a dictation waits.
    if !worker.ready(started + Duration::from_secs(60)) {
        return Err("The natural cleanup helper didn't start. Run it by hand to see why.".into());
    }
    let loaded = started.elapsed();
    let started = Instant::now();
    let cleaned = if presswrite::natural::needs_model(&light) {
        presswrite::natural::polish(&light, |prompt, deadline| worker.complete(prompt, deadline))
    } else {
        light.clone()
    };
    println!("{cleaned}");
    eprintln!(
        "model loaded in {:.2} s · cleanup {:.2} s{}",
        loaded.as_secs_f64(),
        started.elapsed().as_secs_f64(),
        if cleaned != light { " · changed" } else { "" }
    );
    Ok(())
}

/// Any PCM or float WAV; channels are mixed to mono.
fn read_wav(path: &PathBuf) -> Result<(Vec<f32>, u32), String> {
    let mut reader =
        hound::WavReader::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let spec = reader.spec();
    let interleaved: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().collect::<Result<_, _>>(),
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|s| s.map(|v| v as f32 * scale))
                .collect::<Result<_, _>>()
        }
    }
    .map_err(|e| e.to_string())?;
    let channels = spec.channels.max(1) as usize;
    let mono = interleaved
        .chunks(channels)
        .map(|frame| frame.iter().sum::<f32>() / channels as f32)
        .collect();
    Ok((mono, spec.sample_rate))
}
