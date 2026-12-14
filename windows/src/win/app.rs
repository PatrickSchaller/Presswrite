//! App state and the main message loop. The flow follows `Sources/App.swift`:
//! press → listen → release → transcribe → insert, with Escape to cancel.

use super::audio::{self, Level, Microphone};
use super::caret::{self, Reading, Terms};
use super::hook::Record;
use super::insert::{self, Target};
use super::overlay::Overlay;
use super::picker::{Choice, Kind, Picker};
use super::settings::{self, Panel, Pick, Row};
use super::tray::{self, Item, Look, Tray};
use super::util::{
    app_folder, config_path, inform, learned_path, log, log_path, open, warn, wide,
};
use super::{AppEvent, EVENTS, MAIN_WINDOW, WM_APP_EVENT, hook};
use presswrite::config::{Config, TEMPLATE, VAD_MODEL, set_value};
use presswrite::engine::{self, Engine, MAX_SECONDS, Settings, Transcript};
use presswrite::format;
use presswrite::gesture::{Action, Gesture, Source};
use presswrite::shortcut::{MouseShortcut, Shortcut};
use presswrite::spelling;
use presswrite::vocabulary::Vocabulary;
use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW,
    KillTimer, MSG, MSGFLT_ALLOW, PostMessageW, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SetTimer, TranslateMessage, WM_APP, WM_CONTEXTMENU, WM_DESTROY,
    WM_ENDSESSION, WM_LBUTTONUP, WM_QUERYENDSESSION, WM_RBUTTONUP, WM_RENDERALLFORMATS,
    WM_RENDERFORMAT, WM_TIMER, WNDCLASSW, WS_OVERLAPPED,
};

const WM_TRAY: u32 = WM_APP + 2;
const TIMER_LIMIT: usize = 10;
const TIMER_RETRY: usize = 11;
const TIMER_HOLD: usize = 12;
/// How long a lone-modifier shortcut, like LeftCtrl, is held before
/// listening starts. Pressing another key sooner (Ctrl+C) means you're
/// typing, so nothing starts: no microphone, no clipboard access that could
/// get in the way of the copy.
const HOLD_DELAY_MS: u32 = 200;

const COPY_LAST: usize = 1;
const OPEN_SETTINGS: usize = 2;
const RELOAD_SETTINGS: usize = 3;
const OPEN_MODELS: usize = 4;
const QUIT: usize = 5;
const OPEN_LOG: usize = 6;
const KEYBOARD_SHORTCUT: usize = 7;
const MOUSE_SHORTCUT: usize = 8;
const SETTINGS: usize = 9;
const TEACH: usize = 10;
/// The microphone menu: this is "Windows default", and the devices follow.
const MICROPHONE: usize = 100;

#[derive(PartialEq, Eq)]
enum Phase {
    Listening,
    Transcribing,
    Inserting,
}

/// Reading sentences aloud so Presswrite learns how it hears your names and
/// terms (`spelling::script`). The shortcut works as usual, but what you say
/// is compared with the sentence instead of going in anywhere.
struct Practice {
    lines: Vec<spelling::Line>,
    next: usize,
    learned: usize,
}

struct Take {
    id: u64,
    microphone: Option<Microphone>,
    cancel: Arc<AtomicBool>,
    target: Option<Target>,
    phase: Phase,
    released: Option<Instant>,
    /// The clipboard from when you pressed the shortcut, to put back.
    clipboard: insert::Saved,
    /// The text around the cursor, read while you talk.
    field: Reading,
    /// The names and terms on screen, read while you talk.
    screen: Terms,
}

enum Model {
    Loading,
    Ready,
    Failed(String),
}

struct App {
    window: HWND,
    instance: HINSTANCE,
    events: Receiver<AppEvent>,
    config: Config,
    shortcut: Shortcut,
    mouse: Option<MouseShortcut>,
    /// The shortcut picker, while it's open.
    picker: Option<Picker>,
    /// The settings panel, while it's open, and when it last closed.
    panel: Option<Panel>,
    panel_closed: Option<Instant>,
    /// The microphones listed in the menu last time it opened.
    microphones: Vec<String>,
    vocabulary: Arc<Vocabulary>,
    engine: Engine,
    model: Model,
    loaded: Option<Settings>,
    gesture: Gesture,
    /// When a lone-modifier shortcut went down, until `HOLD_DELAY_MS` passes.
    pending: Option<f64>,
    take: Option<Take>,
    practice: Option<Practice>,
    next_id: u64,
    level: Level,
    overlay: Overlay,
    tray: Tray,
    last_text: Option<String>,
    last_result: Option<String>,
    announced: bool,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
}

/// Your vocabulary setting, then the spellings learned from your fixes.
fn vocabulary(config: &Config) -> Arc<Vocabulary> {
    let learned = std::fs::read_to_string(learned_path()).unwrap_or_default();
    let learned: Vec<&str> = learned
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect();
    Arc::new(Vocabulary::new(&format!(
        "{}\n{}",
        config.vocabulary,
        learned.join("\n")
    )))
}

const LEARNED_HEADER: &str = "# Spellings Presswrite learned from your fixes, one \"heard -> correct\" per line.\n\
                              # Delete a line to forget it, or add your own.\n";

/// Adds "heard -> correct" to learned.txt, unless it's there already.
fn learn(heard: &str, correct: &str) -> std::io::Result<bool> {
    use std::io::Write;
    let path = learned_path();
    let line = format!("{heard} -> {correct}");
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    if existing.lines().any(|l| l.trim() == line) {
        return Ok(false);
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)?;
    if existing.is_empty() {
        write!(file, "{LEARNED_HEADER}")?;
    }
    writeln!(file, "{line}")?;
    Ok(true)
}

/// Runs `f` with the app unless it's already in use further up the stack,
/// which can happen while a menu or message box runs its own message loop.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|cell| {
        cell.try_borrow_mut()
            .ok()
            .and_then(|mut app| app.as_mut().map(f))
    })
}

pub fn run() {
    super::crash::install();
    // With no console, a crash would otherwise vanish without a trace.
    std::panic::set_hook(Box::new(|info| {
        warn(&format!(
            "Presswrite hit a bug and may need to be restarted.\n\n{info}\n\nDetails are in {}",
            log_path().display()
        ));
    }));
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let _single = unsafe {
        CreateMutexW(
            std::ptr::null(),
            0,
            wide("Local\\PresswriteDictation").as_ptr(),
        )
    };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        inform("Presswrite is already running. Look for its icon in the notification area.");
        return;
    }

    log(&format!(
        "Presswrite {} started from {}",
        env!("CARGO_PKG_VERSION"),
        app_folder().display()
    ));
    presswrite::engine::route_native_logs(|line| log(&format!("whisper: {line}")));
    let (sender, events) = channel();
    let _ = EVENTS.set(sender);
    let mut problems = Vec::new();
    let config = Config::load_or_create(&config_path()).unwrap_or_else(|error| {
        problems.push(format!(
            "Presswrite couldn’t read its settings, so it’s using the defaults.\n\n{error}"
        ));
        Config::default()
    });
    let shortcut = Shortcut::parse(&config.shortcut).unwrap_or_else(|error| {
        problems.push(format!("{error}\n\nPresswrite is using Ctrl+Shift+Space until you fix the shortcut in Settings."));
        Shortcut::parse("Ctrl+Shift+Space").unwrap()
    });
    let mouse = parse_mouse(&config.mouse_shortcut).unwrap_or_else(|error| {
        problems.push(format!(
            "{error}\n\nThe mouse shortcut is off until you fix it in Settings."
        ));
        None
    });
    if let Err(error) = hook::start() {
        warn(&error);
        return;
    }
    hook::set_shortcut(shortcut.clone());
    hook::set_mouse_shortcut(mouse.clone());
    if let Some(path) = audio::test_audio() {
        log(&format!("Test mode: audio comes from {}", path.display()));
    }

    let window = unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let class = wide("PresswriteMain");
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(procedure);
        wc.hInstance = instance;
        wc.lpszClassName = class.as_ptr();
        RegisterClassW(&wc);
        let window = CreateWindowExW(
            0,
            class.as_ptr(),
            wide("Presswrite").as_ptr(),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        );
        let taskbar_created = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
        TASKBAR_CREATED.with(|id| id.set(taskbar_created));
        // If you run Presswrite as administrator, Windows blocks messages from
        // Explorer unless they're allowed: the tray clicks and the notice
        // that Explorer restarted.
        for message in [taskbar_created, WM_TRAY] {
            ChangeWindowMessageFilterEx(window, message, MSGFLT_ALLOW, std::ptr::null_mut());
        }
        (window, instance)
    };
    let (window, instance) = window;
    MAIN_WINDOW.store(window, Ordering::Release);

    let mut app = App {
        window,
        instance,
        events,
        vocabulary: vocabulary(&config),
        config,
        shortcut,
        mouse,
        picker: None,
        panel: None,
        panel_closed: None,
        microphones: Vec::new(),
        engine: Engine::start(|event| super::post(AppEvent::Engine(event))),
        model: Model::Loading,
        loaded: None,
        gesture: Gesture::default(),
        pending: None,
        take: None,
        practice: None,
        next_id: 1,
        level: Arc::new(AtomicU32::new(0)),
        overlay: Overlay::create(instance),
        tray: Tray::add(window, WM_TRAY),
        last_text: None,
        last_result: None,
        announced: false,
    };
    app.overlay.set_captions(app.config.captions());
    app.load_model();
    app.refresh_tray();
    APP.with(|cell| *cell.borrow_mut() = Some(app));
    for problem in problems {
        warn(&problem);
    }
    unsafe {
        PostMessageW(window, WM_APP_EVENT, 0, 0); // Handle anything queued during startup.
        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    APP.with(|cell| {
        if let Some(mut app) = cell.borrow_mut().take() {
            app.end_take(true);
        }
    });
    // A clipboard waiting to be put back would be lost with the promised text.
    insert::settle();
    log("Presswrite quit");
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_APP_EVENT => drain(window),
        WM_TIMER if wparam == TIMER_RETRY => {
            unsafe { KillTimer(window, TIMER_RETRY) };
            drain(window);
        }
        WM_TIMER if wparam == TIMER_LIMIT => {
            with_app(App::finish);
        }
        WM_TIMER if wparam == TIMER_HOLD => {
            unsafe { KillTimer(window, TIMER_HOLD) };
            with_app(|app| {
                if let Some(time) = app.pending.take() {
                    app.press(Source::Keyboard, time);
                }
            });
        }
        // An app is reading a dictation from the clipboard (see `insert::promise`).
        WM_RENDERFORMAT => insert::render(wparam as u32),
        WM_RENDERALLFORMATS => {
            insert::settle();
        }
        WM_TRAY => {
            let event = (lparam as u32) & 0xFFFF;
            if event == WM_LBUTTONUP {
                if let Some(Some(problem)) = with_app(App::toggle_panel) {
                    warn(&problem);
                }
            } else if event == WM_RBUTTONUP || event == WM_CONTEXTMENU {
                show_menu(window);
            }
        }
        // Something like `taskkill` without /f closed the window: quit cleanly.
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        // Signing out, or the installer replacing Presswrite: agree, then
        // quit so the tray icon is removed.
        WM_QUERYENDSESSION => return 1,
        WM_ENDSESSION if wparam != 0 => unsafe { PostQuitMessage(0) },
        _ if message != 0 && message == TASKBAR_CREATED.with(Cell::get) => {
            with_app(|app| app.tray.restore());
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    0
}

/// Handles queued events one at a time. Message boxes are shown only after
/// the app is released, because they run a nested message loop.
fn drain(window: HWND) {
    loop {
        let handled = with_app(|app| app.events.try_recv().ok().map(|event| app.handle(event)));
        match handled {
            None => {
                // In use further up the stack: try again shortly.
                unsafe { SetTimer(window, TIMER_RETRY, 50, None) };
                return;
            }
            Some(None) => return,
            Some(Some(Some(problem))) => warn(&problem),
            Some(Some(None)) => {}
        }
    }
}

fn show_menu(window: HWND) {
    let Some(items) = with_app(App::menu) else {
        return;
    };
    let Some(command) = tray::show_menu(window, &items) else {
        return;
    };
    if let Some(Some(problem)) = with_app(|app| app.command(command)) {
        warn(&problem);
    }
}

impl App {
    /// Returns a problem to show in a message box, if any.
    fn handle(&mut self, event: AppEvent) -> Option<String> {
        match event {
            AppEvent::ShortcutPressed(source, time) => {
                if source == Source::Keyboard
                    && self.shortcut.is_standalone_modifier()
                    && self.take.is_none()
                {
                    self.pending = Some(time);
                    unsafe { SetTimer(self.window, TIMER_HOLD, HOLD_DELAY_MS, None) };
                } else {
                    self.press(source, time);
                }
            }
            AppEvent::ShortcutReleased(source, time) => {
                // Released before the delay: a tap, which can start hands-free.
                if source == Source::Keyboard
                    && let Some(pressed) = self.pending.take()
                {
                    unsafe { KillTimer(self.window, TIMER_HOLD) };
                    self.press(source, pressed);
                }
                self.release(source, time);
            }
            AppEvent::HoldInterrupted => {
                if self.pending.take().is_some() {
                    unsafe { KillTimer(self.window, TIMER_HOLD) };
                } else if self
                    .take
                    .as_ref()
                    .is_some_and(|t| t.phase == Phase::Listening)
                {
                    log("The shortcut key was used for typing · discarded");
                    self.gesture.reset();
                    self.end_take(true);
                    self.idle("", 0);
                }
            }
            AppEvent::CancelPressed => {
                // Too late once the text is being pasted.
                if self
                    .take
                    .as_ref()
                    .is_some_and(|t| t.phase == Phase::Inserting)
                {
                    return None;
                }
                self.gesture.reset();
                if self.take.is_some() {
                    log("Cancelled with Escape");
                    self.end_take(true);
                    self.idle("Cancelled", 1500);
                } else if self.practice.is_some() {
                    self.stop_practice();
                }
            }
            AppEvent::MaskMenuKey => insert::send_menu_mask(),
            AppEvent::Recorded(result) => {
                if let Some(picker) = self.picker.as_mut() {
                    picker.recorded(result);
                }
            }
            AppEvent::Picked(choice) => return self.picked(choice),
            AppEvent::Engine(engine::Event::Loaded { seconds, summary }) => {
                log(&format!("Speech model ready in {seconds:.1} s · {summary}"));
                self.model = Model::Ready;
                self.refresh_tray();
                if !self.announced {
                    self.announced = true;
                    if self.take.is_none() {
                        self.overlay.flash(
                            &format!("Presswrite is ready · hold {} to talk", self.hold_hint()),
                            3500,
                        );
                    }
                }
            }
            AppEvent::Engine(engine::Event::LoadFailed(error)) => {
                log(&format!("Speech model failed to load: {error}"));
                self.model = Model::Failed(error.clone());
                self.loaded = None; // So Reload Settings tries again.
                self.refresh_tray();
                return Some(model_help(&error, &self.config));
            }
            AppEvent::Engine(engine::Event::Partial { id, text }) => {
                if self
                    .take
                    .as_ref()
                    .is_some_and(|t| t.id == id && t.phase != Phase::Inserting)
                    && self.practice.is_none()
                {
                    self.overlay.preview(&text);
                }
            }
            AppEvent::Engine(engine::Event::Finished { id, result }) => {
                self.transcribed(id, result)
            }
            AppEvent::MicrophoneFailed { id } => {
                if self
                    .take
                    .as_ref()
                    .is_some_and(|t| t.id == id && t.phase == Phase::Listening)
                {
                    log("The microphone stopped");
                    self.gesture.reset();
                    self.end_take(true);
                    self.idle("The microphone stopped · try again", 2800);
                }
            }
            AppEvent::Delivered { id, message, at } => {
                if let Some(take) = self.take.as_ref().filter(|t| t.id == id) {
                    let elapsed = take
                        .released
                        .map(|released| at.duration_since(released).as_secs_f64())
                        .unwrap_or_default();
                    log(&format!("{message} · {elapsed:.2} s after release"));
                    self.last_result =
                        Some(format!("{message} · {elapsed:.1} s after you stopped"));
                    self.end_take(false);
                    let done = message == "Inserted" || message == "Typed";
                    self.overlay.flash(&message, if done { 900 } else { 3500 });
                }
            }
            AppEvent::Panel(pick) => return self.panel_pick(pick),
            AppEvent::Learned { heard, correct } => match learn(&heard, &correct) {
                Ok(true) => {
                    log("Learned a spelling from a fix");
                    self.vocabulary = vocabulary(&self.config);
                    if self.take.is_none() && self.practice.is_none() {
                        self.overlay
                            .flash(&format!("Learned · {heard} → {correct}"), 2500);
                    }
                }
                Ok(false) => {}
                Err(error) => log(&format!("Couldn’t save a learned spelling: {error}")),
            },
        }
        None
    }

    fn press(&mut self, source: Source, time: f64) {
        // Ignore the shortcut while the previous dictation is still being typed out.
        if self
            .take
            .as_ref()
            .is_some_and(|t| t.phase != Phase::Listening)
        {
            return;
        }
        let action = self.gesture.press(source, time);
        self.apply(action);
    }

    fn release(&mut self, source: Source, time: f64) {
        if self
            .take
            .as_ref()
            .is_some_and(|t| t.phase == Phase::Listening)
        {
            let action = self.gesture.release(source, time);
            self.apply(action);
        }
    }

    fn apply(&mut self, action: Action) {
        match action {
            Action::None => {}
            Action::Start => {
                self.begin();
                if self.take.is_none() {
                    self.gesture.reset();
                }
            }
            Action::Discard => {
                // A lone quick tap. Throw the audio away.
                log("Quick tap · discarded");
                self.end_take(true);
                self.idle("", 0);
            }
            Action::KeepListening => {
                self.overlay
                    .show("Listening · tap to stop", Some(self.level.clone()));
                self.tray.set(
                    Look::Listening,
                    "Presswrite · listening · tap the shortcut to stop",
                );
            }
            Action::Finish => self.finish(),
        }
    }

    fn begin(&mut self) {
        if self.take.is_some() {
            return;
        }
        if let Model::Failed(error) = &self.model {
            let short: String = error.chars().take(90).collect();
            self.overlay
                .flash(&format!("Speech model unavailable · {short}"), 5000);
            return;
        }
        let id = self.next_id;
        self.next_id += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        let target = Target::current();
        self.level.store(0, Ordering::Relaxed);
        let clipboard = insert::save_clipboard(self.config.restore_clipboard);
        let field = caret::start(self.config.smart_spacing);
        caret::stop_watching();
        let screen = caret::screen(self.config.screen_spelling);
        match audio::start(
            id,
            &self.engine,
            &self.config.microphone,
            self.vocabulary.clone(),
            cancel.clone(),
            self.level.clone(),
            self.config.live_preview,
        ) {
            Ok(microphone) => {
                log(&format!(
                    "Listening for {} · {}",
                    target.map_or("no window".into(), |t| t.app_name()),
                    microphone.description
                ));
                self.take = Some(Take {
                    id,
                    microphone: Some(microphone),
                    cancel,
                    target,
                    phase: Phase::Listening,
                    released: None,
                    clipboard,
                    field,
                    screen,
                });
                hook::arm_cancel(true);
                unsafe { SetTimer(self.window, TIMER_LIMIT, (MAX_SECONDS * 1000) as u32, None) };
                let label = if matches!(self.model, Model::Loading) {
                    "Listening · model still loading"
                } else if self.practice.is_some() {
                    "Listening · read the sentence aloud"
                } else {
                    "Listening"
                };
                self.overlay.show(label, Some(self.level.clone()));
                self.tray.set(Look::Listening, "Presswrite · listening");
            }
            Err(error) => {
                log(&format!("Couldn’t start listening: {error}"));
                cancel.store(true, Ordering::Relaxed);
                self.idle(&error, 4000);
            }
        }
    }

    fn finish(&mut self) {
        let Some(take) = self.take.as_mut().filter(|t| t.phase == Phase::Listening) else {
            return;
        };
        take.microphone = None; // Stops capture; all captured audio is already queued.
        let released = Instant::now();
        take.released = Some(released);
        take.phase = Phase::Transcribing;
        self.engine.finish(take.id, released);
        self.gesture.reset();
        unsafe { KillTimer(self.window, TIMER_LIMIT) };
        self.overlay.show("Transcribing", None);
        self.tray.set(Look::Working, "Presswrite · transcribing");
    }

    fn transcribed(&mut self, id: u64, result: Result<Transcript, String>) {
        let Some(take) = self
            .take
            .as_mut()
            .filter(|t| t.id == id && t.phase == Phase::Transcribing)
        else {
            return;
        };
        match &result {
            Ok(t) => log(&format!(
                "Transcribed {:.1} s of audio · {}/{} sections ready on release · {:.2} s from release to text · {} characters{}{}",
                t.audio_seconds,
                t.ready_on_release,
                t.sections,
                t.release_to_text.as_secs_f64(),
                t.text.chars().count(),
                if t.reused_preview {
                    " · preview reused"
                } else {
                    ""
                },
                if t.polished { " · cleaned up" } else { "" }
            )),
            Err(error) => log(&format!("Transcription failed: {error}")),
        }
        if self.practice.is_some() {
            self.end_take(false);
            self.practiced(result.map(|t| t.text));
            return;
        }
        match result {
            Ok(transcript) if transcript.text.is_empty() => {
                self.end_take(false);
                self.overlay.flash("No speech heard", 1800);
            }
            Ok(transcript) => {
                take.phase = Phase::Inserting;
                hook::arm_cancel(false);
                // Whatever was read by now; the screen isn't worth a wait.
                let text = match take.screen.get() {
                    Some(terms) => spelling::respell(&transcript.text, terms),
                    None => transcript.text.clone(),
                };
                if text != transcript.text {
                    log("Spelled a word the way the screen does");
                } else if self.config.screen_spelling && take.screen.get().is_none() {
                    log("The screen wasn't read in time to check spellings");
                }
                let text = if self.config.formatting {
                    format::apply(&text)
                } else {
                    text
                };
                insert::deliver(
                    id,
                    text.clone(),
                    take.target,
                    take.clipboard.clone(),
                    take.field.clone(),
                    insert::Options {
                        types: self.config.types(),
                        trailing_space: self.config.trailing_space,
                        learn: self.config.learn_fixes,
                    },
                );
                self.last_text = Some(text);
            }
            Err(error) => {
                self.end_take(false);
                self.overlay.flash(&error, 4000);
            }
        }
    }

    fn end_take(&mut self, cancel: bool) {
        if let Some(take) = self.take.take()
            && cancel
        {
            take.cancel.store(true, Ordering::Relaxed);
        }
        // While practicing, Escape between sentences stops practice.
        hook::arm_cancel(self.practice.is_some());
        unsafe { KillTimer(self.window, TIMER_LIMIT) };
        self.refresh_tray();
    }

    /// After a take that put nothing in: the practice sentence again with
    /// `note` above it, or `note` for a moment (nothing for an empty one).
    fn idle(&mut self, note: &str, milliseconds: u32) {
        if self.practice.is_some() {
            self.show_practice(if note.is_empty() { None } else { Some(note) });
        } else if note.is_empty() {
            self.overlay.hide();
        } else {
            self.overlay.flash(note, milliseconds);
        }
    }

    /// Starts reading practice sentences for the names and terms in your
    /// vocabulary, or stops it.
    fn teach(&mut self) {
        if self.practice.is_some() {
            self.stop_practice();
            return;
        }
        if !matches!(self.model, Model::Ready) {
            self.overlay
                .flash("The speech model isn’t ready yet · try again in a moment", 3000);
            return;
        }
        let vocabulary = self.vocabulary.clone();
        let terms: Vec<&str> = vocabulary.prompt.split(", ").collect();
        let lines = spelling::script(&terms);
        if lines.is_empty() {
            self.overlay.flash(
                "Add names and terms under vocabulary in the settings file first",
                4000,
            );
            return;
        }
        if self.panel.take().is_some() {
            self.panel_closed = Some(Instant::now());
        }
        self.end_take(true);
        self.gesture.reset();
        log(&format!("Practice started · {} sentences", lines.len()));
        self.practice = Some(Practice {
            lines,
            next: 0,
            learned: 0,
        });
        hook::arm_cancel(true);
        self.show_practice(None);
    }

    /// The next sentence to read, with `note` (or how to start) above it.
    fn show_practice(&self, note: Option<&str>) {
        let Some(practice) = &self.practice else {
            return;
        };
        let count = format!("{} of {}", practice.next + 1, practice.lines.len());
        let status = match note {
            Some(note) => format!("{note} · {count}"),
            None => format!("Hold {} and read this · {count} · Esc stops", self.hold_hint()),
        };
        self.overlay.show(&status, None);
        self.overlay.preview(&practice.lines[practice.next].sentence);
    }

    /// Compares what you said with the sentence and learns how you were heard.
    /// The text itself is never logged.
    fn practiced(&mut self, result: Result<String, String>) {
        let Some(practice) = self.practice.as_mut() else {
            return;
        };
        let text = match result {
            Ok(text) if text.is_empty() => return self.show_practice(Some("No speech heard · try again")),
            Ok(text) => text,
            Err(error) => return self.show_practice(Some(&error)),
        };
        let line = &practice.lines[practice.next];
        practice.next += 1;
        let note = match spelling::practiced(&text, line) {
            Some((heard, correct)) => match learn(&heard, &correct) {
                Ok(_) => {
                    log("Practice: learned a spelling");
                    practice.learned += 1;
                    format!("Learned {heard} → {correct}")
                }
                Err(error) => {
                    log(&format!("Couldn’t save a learned spelling: {error}"));
                    "Couldn’t save that one".into()
                }
            },
            None => "Next one".into(),
        };
        let (next, total, learned) = (practice.next, practice.lines.len(), practice.learned);
        self.vocabulary = vocabulary(&self.config);
        if next < total {
            self.show_practice(Some(&note));
        } else {
            self.practice = None;
            hook::arm_cancel(false);
            log(&format!("Practice done · learned {learned}"));
            self.overlay.flash(
                &format!("Done · learned {learned} · see Learned spellings in Settings"),
                5000,
            );
        }
    }

    fn stop_practice(&mut self) {
        if let Some(practice) = self.practice.take() {
            log(&format!("Practice stopped · learned {}", practice.learned));
            hook::arm_cancel(false);
            self.overlay
                .flash(&format!("Practice stopped · learned {}", practice.learned), 2500);
        }
    }

    fn load_model(&mut self) {
        let settings = Settings {
            model: self.config.model_path(&app_folder()),
            use_gpu: self.config.use_gpu,
            beam_size: self.config.beam_size.clamp(1, 8),
            full_window: false,
            vad: Some(app_folder().join("models").join(VAD_MODEL)),
            cleanup: self
                .config
                .natural_cleanup
                .then(|| presswrite::config::cleanup_files(&app_folder())),
        };
        if self.loaded.as_ref() == Some(&settings) {
            return;
        }
        // A model folder is Parakeet, which has no GPU or beam settings.
        let whisper = if settings.model.is_dir() {
            String::new()
        } else {
            format!(
                " · GPU {} · beam {}",
                if settings.use_gpu { "on" } else { "off" },
                settings.beam_size
            )
        };
        log(&format!(
            "Loading {}{whisper} · shortcut {}",
            settings.model.display(),
            self.hold_hint()
        ));
        self.model = Model::Loading;
        self.loaded = Some(settings.clone());
        self.engine.load(settings);
    }

    fn status(&self) -> String {
        match &self.model {
            Model::Loading => "Loading the speech model…".into(),
            Model::Failed(_) => "Speech model unavailable".into(),
            Model::Ready => format!("Ready · hold {} to talk", self.hold_hint()),
        }
    }

    fn refresh_tray(&mut self) {
        let look = match self.model {
            Model::Failed(_) => Look::Problem,
            Model::Loading => Look::Working,
            Model::Ready => Look::Idle,
        };
        let tip = format!("Presswrite · {}", self.status());
        self.tray.set(look, &tip);
    }

    fn menu(&mut self) -> Vec<Item> {
        let microphones = self.microphone_items();
        let mut items = vec![Item::Label(self.status())];
        if let Some(result) = &self.last_result {
            items.push(Item::Label(result.clone()));
        }
        items.extend([
            Item::Separator,
            Item::Command(SETTINGS, "Settings…".into(), true),
            Item::Command(
                COPY_LAST,
                "Copy Last Dictation".into(),
                self.last_text.is_some(),
            ),
            Item::Command(KEYBOARD_SHORTCUT, "Keyboard Shortcut…".into(), true),
            Item::Command(MOUSE_SHORTCUT, "Mouse Shortcut…".into(), true),
            Item::Command(
                TEACH,
                if self.practice.is_some() {
                    "Stop Teaching".into()
                } else {
                    "Teach My Words…".into()
                },
                true,
            ),
            Item::Submenu("Microphone".into(), microphones),
            Item::Separator,
            Item::Command(OPEN_SETTINGS, "Open Settings File…".into(), true),
            Item::Command(
                RELOAD_SETTINGS,
                "Reload Settings".into(),
                self.take.is_none(),
            ),
            Item::Command(OPEN_MODELS, "Open Models Folder".into(), true),
            Item::Command(OPEN_LOG, "Open Log".into(), true),
            Item::Separator,
            Item::Command(QUIT, "Quit Presswrite".into(), true),
        ]);
        items
    }

    /// "Windows Default" and each microphone, the current one checked.
    fn microphone_items(&mut self) -> Vec<Item> {
        self.microphones = audio::microphones();
        let current = &self.config.microphone;
        let mut microphones = vec![Item::Check(
            MICROPHONE,
            "Windows Default".into(),
            current.is_empty(),
        )];
        microphones.extend(self.microphones.iter().enumerate().map(|(index, name)| {
            // A single & would underline the next letter in a menu.
            Item::Check(
                MICROPHONE + 1 + index,
                name.replace('&', "&&"),
                name == current,
            )
        }));
        microphones
    }

    fn command(&mut self, command: usize) -> Option<String> {
        match command {
            COPY_LAST => {
                if let Some(text) = &self.last_text {
                    let copied = insert::write_clipboard_text(text);
                    self.overlay.flash(
                        if copied {
                            "Copied · press Ctrl+V"
                        } else {
                            "Clipboard busy · try again"
                        },
                        1800,
                    );
                }
            }
            SETTINGS => return self.toggle_panel(),
            OPEN_SETTINGS => open(Some("notepad.exe"), &config_path()),
            RELOAD_SETTINGS => return self.reload(true),
            OPEN_MODELS => {
                let folder = app_folder().join("models");
                let _ = std::fs::create_dir_all(&folder);
                open(None, &folder);
            }
            OPEN_LOG => open(Some("notepad.exe"), &log_path()),
            KEYBOARD_SHORTCUT => self.pick(Kind::Keyboard),
            MOUSE_SHORTCUT => self.pick(Kind::Mouse),
            TEACH => self.teach(),
            MICROPHONE => return self.save_setting("microphone", ""),
            _ if command > MICROPHONE => {
                if let Some(name) = self.microphones.get(command - MICROPHONE - 1).cloned() {
                    return self.save_setting("microphone", &name);
                }
            }
            QUIT => {
                self.end_take(true);
                insert::settle();
                unsafe { PostQuitMessage(0) };
            }
            _ => {}
        }
        None
    }

    /// Reads the settings file again and applies it, announcing it in the
    /// overlay if `announce`.
    fn reload(&mut self, announce: bool) -> Option<String> {
        let config = match Config::load_or_create(&config_path()) {
            Ok(config) => config,
            Err(error) => {
                return Some(format!("Presswrite kept its previous settings.\n\n{error}"));
            }
        };
        let shortcut = match Shortcut::parse(&config.shortcut) {
            Ok(shortcut) => shortcut,
            Err(error) => {
                return Some(format!("Presswrite kept its previous settings.\n\n{error}"));
            }
        };
        let mouse = match parse_mouse(&config.mouse_shortcut) {
            Ok(mouse) => mouse,
            Err(error) => {
                return Some(format!("Presswrite kept its previous settings.\n\n{error}"));
            }
        };
        hook::set_shortcut(shortcut.clone());
        hook::set_mouse_shortcut(mouse.clone());
        self.gesture.reset();
        self.pending = None;
        self.vocabulary = vocabulary(&config);
        self.shortcut = shortcut;
        self.mouse = mouse;
        self.config = config;
        self.overlay.set_captions(self.config.captions());
        self.load_model();
        self.refresh_tray();
        let rows = self.rows();
        if let Some(panel) = &self.panel {
            panel.update(rows);
        }
        if announce {
            self.overlay.flash(
                &format!("Settings reloaded · hold {} to talk", self.hold_hint()),
                2500,
            );
        }
        None
    }

    /// Opens the settings panel, or closes it.
    fn toggle_panel(&mut self) -> Option<String> {
        if self.panel.take().is_some() {
            self.panel_closed = Some(Instant::now());
            return None;
        }
        // Clicking the icon while the panel is open closes the panel first,
        // as it loses focus. That click shouldn't open it again.
        if self
            .panel_closed
            .is_some_and(|closed| closed.elapsed() < Duration::from_millis(400))
        {
            return None;
        }
        // Pick up changes made to the settings file by hand.
        if self.take.is_none()
            && let Some(problem) = self.reload(false)
        {
            return Some(problem);
        }
        self.panel = Some(Panel::open(self.instance, self.rows()));
        None
    }

    /// The settings that matter day to day, as they are now.
    fn rows(&self) -> Vec<Row> {
        let config = &self.config;
        vec![
            Row::Header {
                title: format!("Presswrite {}", env!("CARGO_PKG_VERSION")),
                status: self.status(),
            },
            Row::Section("Shortcuts"),
            Row::Link {
                action: settings::Action::KeyboardShortcut,
                label: "Keyboard",
                value: self.shortcut.label.clone(),
            },
            Row::Link {
                action: settings::Action::MouseShortcut,
                label: "Mouse",
                value: self
                    .mouse
                    .as_ref()
                    .map_or_else(|| "Off".into(), |mouse| mouse.label.clone()),
            },
            Row::Link {
                action: settings::Action::Microphone,
                label: "Microphone",
                value: if config.microphone.is_empty() {
                    "Windows default".into()
                } else {
                    config.microphone.clone()
                },
            },
            Row::Section("While you talk"),
            Row::Switch {
                key: "live_preview",
                label: "Live preview",
                on: config.live_preview,
            },
            Row::Choice {
                key: "overlay",
                label: "Preview style",
                options: &[("captions", "Captions"), ("classic", "Classic")],
                current: config.overlay.clone(),
            },
            Row::Section("Corrections and spelling"),
            Row::Switch {
                key: "natural_cleanup",
                label: "Spoken corrections",
                on: config.natural_cleanup,
            },
            Row::Switch {
                key: "screen_spelling",
                label: "Spell names like the screen",
                on: config.screen_spelling,
            },
            Row::Switch {
                key: "learn_fixes",
                label: "Learn from my fixes",
                on: config.learn_fixes,
            },
            Row::Link {
                action: settings::Action::Teach,
                label: "Teach my words",
                value: "Read aloud".into(),
            },
            Row::Section("Putting text in"),
            Row::Choice {
                key: "insert",
                label: "Insert by",
                options: &[("paste", "Pasting"), ("type", "Typing")],
                current: config.insert.clone(),
            },
            Row::Switch {
                key: "restore_clipboard",
                label: "Put my clipboard back",
                on: config.restore_clipboard,
            },
            Row::Switch {
                key: "smart_spacing",
                label: "Smart spacing",
                on: config.smart_spacing,
            },
            Row::Switch {
                key: "formatting",
                label: "Format greetings and lists",
                on: config.formatting,
            },
            Row::Links(&[
                (settings::Action::SettingsFile, "Settings file"),
                (settings::Action::Learned, "Learned spellings"),
                (settings::Action::Log, "Log"),
            ]),
        ]
    }

    fn panel_pick(&mut self, pick: Pick) -> Option<String> {
        match pick {
            Pick::Closed(window) => {
                if self
                    .panel
                    .as_ref()
                    .is_some_and(|panel| panel.window as usize == window)
                {
                    self.panel = None;
                    self.panel_closed = Some(Instant::now());
                }
            }
            Pick::Set(key, value) => return self.save(key, value, false),
            Pick::Do(settings::Action::KeyboardShortcut) => self.pick(Kind::Keyboard),
            Pick::Do(settings::Action::MouseShortcut) => self.pick(Kind::Mouse),
            Pick::Do(settings::Action::Microphone) => {
                let items = self.microphone_items();
                // Owned by the panel, so choosing doesn't close it.
                let owner = self.panel.as_ref().map_or(self.window, |panel| panel.window);
                if let Some(command) = tray::show_menu(owner, &items) {
                    return self.command(command);
                }
            }
            Pick::Do(settings::Action::SettingsFile) => open(Some("notepad.exe"), &config_path()),
            Pick::Do(settings::Action::Learned) => {
                let path = learned_path();
                if !path.exists() {
                    let _ = std::fs::write(&path, LEARNED_HEADER);
                }
                open(Some("notepad.exe"), &path);
            }
            Pick::Do(settings::Action::Log) => open(Some("notepad.exe"), &log_path()),
            Pick::Do(settings::Action::Teach) => self.teach(),
        }
        None
    }

    /// "Ctrl+Shift+Space", or "Ctrl+Shift+Space or Mouse4".
    fn hold_hint(&self) -> String {
        match &self.mouse {
            Some(mouse) => format!("{} or {}", self.shortcut.label, mouse.label),
            None => self.shortcut.label.clone(),
        }
    }

    /// Opens the shortcut picker. Dictation is off while it's open.
    fn pick(&mut self, kind: Kind) {
        if let Some(picker) = self.picker.as_ref().filter(|picker| picker.kind == kind) {
            picker.bring_to_front();
            return;
        }
        self.stop_practice();
        self.end_take(true);
        self.overlay.hide();
        self.gesture.reset();
        let current = match kind {
            Kind::Keyboard => self.shortcut.label.clone(),
            Kind::Mouse => self
                .mouse
                .as_ref()
                .map_or_else(|| "Off".into(), |mouse| mouse.label.clone()),
        };
        self.picker = None; // Closes one that's already open.
        self.picker = Some(Picker::open(self.instance, kind, &current));
        hook::record(match kind {
            Kind::Keyboard => Record::Keyboard,
            Kind::Mouse => Record::Mouse,
        });
    }

    fn picked(&mut self, choice: Choice) -> Option<String> {
        let picker = self.picker.take()?;
        hook::record(Record::Off);
        let key = match picker.kind {
            Kind::Keyboard => "shortcut",
            Kind::Mouse => "mouse_shortcut",
        };
        let value = match (choice, picker.kind) {
            (Choice::Save, _) => picker.selection.clone()?,
            (Choice::Reset, Kind::Keyboard) => "Ctrl+Shift+Space".into(),
            (Choice::Reset, Kind::Mouse) => String::new(),
            (Choice::Cancel, _) => return None,
        };
        drop(picker);
        self.save_setting(key, &value)
    }

    /// Changes one setting in the settings file, keeping your comments and
    /// other settings, then applies it.
    fn save_setting(&mut self, key: &str, value: &str) -> Option<String> {
        self.save(key, value.into(), true)
    }

    fn save(&mut self, key: &str, value: toml::Value, announce: bool) -> Option<String> {
        let path = config_path();
        let text = std::fs::read_to_string(&path).unwrap_or_else(|_| TEMPLATE.into());
        if let Err(error) = std::fs::write(&path, set_value(&text, key, value.clone())) {
            return Some(format!("Presswrite couldn’t save its settings.\n\n{error}"));
        }
        log(&format!("Set {key} to {value}"));
        self.reload(announce)
    }
}

/// The mouse shortcut, or None when the setting is empty.
fn parse_mouse(text: &str) -> Result<Option<MouseShortcut>, String> {
    if text.trim().is_empty() {
        Ok(None)
    } else {
        MouseShortcut::parse(text).map(Some)
    }
}

fn model_help(error: &str, config: &Config) -> String {
    if error.starts_with("Model not found") {
        format!(
            "{error}\n\nRun scripts\\get-model.ps1 to download the speech model ({}) into the models folder \
             next to Presswrite.exe, then choose Reload Settings from the tray menu.",
            config.model
        )
    } else {
        format!(
            "{error}\n\nIf this mentions the GPU, try use_gpu = false in Settings, then Reload Settings."
        )
    }
}
