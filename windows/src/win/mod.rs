//! The Windows app: a tray icon, a global shortcut, the microphone, a small
//! status overlay, and paste-at-cursor.
//!
//! Threads:
//! - main: the window message loop, tray menu, overlay and app state (`app`)
//! - hooks: watch for the keyboard and mouse shortcuts and Escape, and record
//!   new shortcuts for the picker (`hook`)
//! - audio: cpal's capture callback forwards samples to the speech engine (`audio`)
//! - speech: Whisper on its own thread (`presswrite::engine`)
//! - a short-lived thread per paste, so waiting never blocks the UI, and one
//!   that reads the text around the cursor while you talk (`insert`, `caret`)
//! - one that reads the words on screen while you talk, and one that watches
//!   a dictation for a fix after it goes in (`caret`)
//!
//! Other threads talk to the main thread with `post`, which queues an
//! `AppEvent` and wakes the message loop.

mod app;
mod audio;
mod caret;
mod crash;
mod hook;
mod insert;
mod overlay;
mod picker;
mod settings;
mod tray;
mod util;

use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::mpsc::Sender;
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub use app::run;

pub enum AppEvent {
    ShortcutPressed(presswrite::gesture::Source, f64),
    ShortcutReleased(presswrite::gesture::Source, f64),
    /// The shortcut picker's recording: how the shortcut is written in the
    /// settings file, or why it can't be used.
    Recorded(Result<String, String>),
    /// A button in the shortcut picker was clicked, or it was closed.
    Picked(picker::Choice),
    CancelPressed,
    /// Modifiers were part of a swallowed shortcut. Send a harmless key so
    /// releasing them alone doesn't open the menu bar or Start, or switch the
    /// keyboard layout.
    MaskMenuKey,
    /// Another key or a click while a lone-modifier shortcut, like LeftCtrl,
    /// was held: you're typing Ctrl+C, not dictating.
    HoldInterrupted,
    Engine(presswrite::engine::Event),
    MicrophoneFailed {
        id: u64,
    },
    Delivered {
        id: u64,
        message: String,
        /// When the text was pasted, typed or copied.
        at: std::time::Instant,
    },
    /// Something you did in the settings panel.
    Panel(settings::Pick),
    /// A fix you made to a dictation, to add to the learned spellings.
    Learned {
        heard: String,
        correct: String,
    },
}

pub const WM_APP_EVENT: u32 = WM_APP + 1;

static EVENTS: OnceLock<Sender<AppEvent>> = OnceLock::new();
static MAIN_WINDOW: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

pub fn post(event: AppEvent) {
    if let Some(events) = EVENTS.get() {
        let _ = events.send(event);
    }
    let window = MAIN_WINDOW.load(Ordering::Acquire);
    if !window.is_null() {
        unsafe { PostMessageW(window, WM_APP_EVENT, 0, 0) };
    }
}
