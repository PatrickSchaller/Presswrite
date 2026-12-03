//! Low-level keyboard and mouse hooks on their own thread. `RegisterHotKey`
//! can't be used for hold-to-talk because it never reports the key being
//! released, and it can't watch mouse buttons at all.
//!
//! The hooks swallow the shortcut's main key or mouse button (so Space doesn't
//! type a space, and a side button doesn't go Back in the browser) but let
//! modifiers through. A shortcut that is a modifier on its own, like LeftCtrl,
//! isn't swallowed: pressing another key or button while holding it reports
//! `HoldInterrupted`, so Ctrl+C still copies. While a dictation is active
//! Escape is swallowed too and reported as a cancel. While the shortcut picker
//! is open, the next key or button is recorded instead.
//!
//! Keys Presswrite sends itself carry `INJECTED` and are ignored. Keys and
//! clicks other software simulates are not: mouse utilities such as Logitech
//! Options+ often send extra buttons that way. The callbacks only check a few
//! flags and queue an event: Windows removes hooks that take too long.

use super::{AppEvent, post, util::now};
use presswrite::gesture::Source;
use presswrite::shortcut::{MouseButton, MouseShortcut, Shortcut, Trigger, VK_ESCAPE, is_modifier};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU16, Ordering};
use std::sync::mpsc::channel;
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT,
    SetWindowsHookExW, TranslateMessage, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_KEYUP,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_RBUTTONDOWN, WM_RBUTTONUP,
    WM_SYSKEYDOWN, WM_SYSKEYUP, WM_XBUTTONDOWN, WM_XBUTTONUP,
};

/// Marks the keys Presswrite sends itself (Ctrl+V, the menu mask key) in
/// their extra-info field, so the hooks can ignore them.
pub const INJECTED: usize = 0x5072_5772; // "PrWr"

static SHORTCUT: Mutex<Option<Shortcut>> = Mutex::new(None);
static MOUSE: Mutex<Option<MouseShortcut>> = Mutex::new(None);
static HELD: AtomicBool = AtomicBool::new(false);
/// The shortcut's key went down without the right modifiers and was let
/// through, so its repeats and release must be let through too.
static PASSED: AtomicBool = AtomicBool::new(false);
/// The mouse button whose press was swallowed (see `button_code`), so its
/// release is swallowed too. 0 when none.
static MOUSE_SWALLOWED: AtomicU8 = AtomicU8::new(0);
/// Whether that press started dictation, rather than being recorded.
static MOUSE_HELD: AtomicBool = AtomicBool::new(false);
/// The same as `HELD` and `PASSED`, for a mouse shortcut that is a key
/// sent by mouse software.
static MOUSE_KEY_HELD: AtomicBool = AtomicBool::new(false);
static MOUSE_KEY_PASSED: AtomicBool = AtomicBool::new(false);
static CANCEL_ARMED: AtomicBool = AtomicBool::new(false);
/// What the shortcut picker is recording, if it's open (see `Record`).
static RECORDING: AtomicU8 = AtomicU8::new(0);
/// A modifier pressed with nothing after it yet, so releasing RightCtrl,
/// RightAlt or RightShift alone can be recorded.
static LONE_MODIFIER: AtomicU16 = AtomicU16::new(0);

/// What the shortcut picker listens for. Dictation is off meanwhile.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Record {
    Off = 0,
    Keyboard = 1,
    Mouse = 2,
}

pub fn set_shortcut(shortcut: Shortcut) {
    *SHORTCUT.lock().unwrap() = Some(shortcut);
    HELD.store(false, Ordering::Release);
    PASSED.store(false, Ordering::Release);
}

pub fn set_mouse_shortcut(shortcut: Option<MouseShortcut>) {
    *MOUSE.lock().unwrap() = shortcut;
    MOUSE_HELD.store(false, Ordering::Release);
    MOUSE_KEY_HELD.store(false, Ordering::Release);
    MOUSE_KEY_PASSED.store(false, Ordering::Release);
}

pub fn record(what: Record) {
    LONE_MODIFIER.store(0, Ordering::Release);
    RECORDING.store(what as u8, Ordering::Release);
}

fn recording() -> Record {
    match RECORDING.load(Ordering::Acquire) {
        1 => Record::Keyboard,
        2 => Record::Mouse,
        _ => Record::Off,
    }
}

/// While true, Escape cancels the dictation instead of reaching the app.
pub fn arm_cancel(armed: bool) {
    CANCEL_ARMED.store(armed, Ordering::Release);
}

pub fn start() -> Result<(), String> {
    let (ready, installed) = channel();
    std::thread::Builder::new()
        .name("presswrite-hooks".into())
        .spawn(move || unsafe {
            // Windows drops a hook that answers too slowly, and speech
            // recognition keeps the other cores busy.
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
            let instance = GetModuleHandleW(std::ptr::null());
            let keys = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), instance, 0);
            let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), instance, 0);
            let _ = ready.send(!keys.is_null() && !mouse.is_null());
            if keys.is_null() || mouse.is_null() {
                return;
            }
            let mut message: MSG = std::mem::zeroed();
            while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        })
        .map_err(|e| e.to_string())?;
    match installed.recv() {
        Ok(true) => Ok(()),
        _ => Err("Windows didn’t allow the keyboard and mouse shortcut hooks.".into()),
    }
}

unsafe extern "system" fn keyboard(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for WH_KEYBOARD_LL, lparam points to a KBDLLHOOKSTRUCT.
        let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        if info.dwExtraInfo != INJECTED {
            let message = wparam as u32;
            let down = message == WM_KEYDOWN || message == WM_SYSKEYDOWN;
            let up = message == WM_KEYUP || message == WM_SYSKEYUP;
            if handle(info.vkCode as u16, down, up) {
                return 1; // Swallow the key.
            }
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

unsafe extern "system" fn mouse(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // Called for every mouse move, so only button messages go further.
        let (button, down) = match wparam as u32 {
            WM_LBUTTONDOWN => (Some(MouseButton::Left), true),
            WM_LBUTTONUP => (Some(MouseButton::Left), false),
            WM_RBUTTONDOWN => (Some(MouseButton::Right), true),
            WM_RBUTTONUP => (Some(MouseButton::Right), false),
            WM_MBUTTONDOWN => (Some(MouseButton::Middle), true),
            WM_MBUTTONUP => (Some(MouseButton::Middle), false),
            message @ (WM_XBUTTONDOWN | WM_XBUTTONUP) => {
                // SAFETY: for WH_MOUSE_LL, lparam points to an MSLLHOOKSTRUCT.
                let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
                // The high word says which side button: 1 is XBUTTON1 (Back).
                let button = if info.mouseData >> 16 == 1 {
                    MouseButton::Back
                } else {
                    MouseButton::Forward
                };
                (Some(button), message == WM_XBUTTONDOWN)
            }
            _ => (None, false),
        };
        if let Some(button) = button {
            // SAFETY: for WH_MOUSE_LL, lparam points to an MSLLHOOKSTRUCT.
            let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
            if info.dwExtraInfo != INJECTED && handle_mouse(button, down) {
                return 1; // Swallow the click.
            }
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

fn handle(key: u16, down: bool, up: bool) -> bool {
    match recording() {
        Record::Keyboard => return record_key(key, down, up),
        Record::Mouse => return record_mouse_key(key, down),
        Record::Off => {}
    }
    if down && key == VK_ESCAPE && CANCEL_ARMED.load(Ordering::Acquire) {
        post(AppEvent::CancelPressed);
        return true;
    }
    if let Ok(guard) = SHORTCUT.try_lock()
        && let Some(shortcut) = guard.as_ref()
    {
        // Another key while a lone modifier is held: you're typing a chord.
        if down
            && key != shortcut.key
            && shortcut.is_standalone_modifier()
            && HELD.load(Ordering::Acquire)
        {
            post(AppEvent::HoldInterrupted);
        }
        let wanted = [shortcut.ctrl, shortcut.shift, shortcut.alt, shortcut.win];
        if key == shortcut.key {
            let mask = shortcut.has_modifiers() || opens_menu(key);
            return key_shortcut(
                down,
                up,
                wanted,
                (shortcut.is_standalone_modifier(), mask),
                (&HELD, &PASSED),
                Source::Keyboard,
            );
        }
    }
    if let Ok(guard) = MOUSE.try_lock()
        && let Some(shortcut) = guard.as_ref()
        && shortcut.trigger == Trigger::Key(key)
    {
        let wanted = [shortcut.ctrl, shortcut.shift, shortcut.alt, shortcut.win];
        let mask = wanted.contains(&true) || opens_menu(key);
        return key_shortcut(
            down,
            up,
            wanted,
            (is_modifier(key), mask),
            (&MOUSE_KEY_HELD, &MOUSE_KEY_PASSED),
            Source::Mouse,
        );
    }
    false
}

/// Alt or Win, which open the menu bar or Start when released on their own.
fn opens_menu(key: u16) -> bool {
    matches!(key, 0x12 | 0xA4 | 0xA5 | 0x5B | 0x5C)
}

/// Handles a press or release of a shortcut's key. Returns whether to
/// swallow it. A lone modifier is never swallowed, so it still works in
/// other shortcuts. `mask` sends a harmless key with the press, so releasing
/// the modifiers alone doesn't open the menu bar or Start, or switch the
/// keyboard layout.
fn key_shortcut(
    down: bool,
    up: bool,
    wanted: [bool; 4],
    (lone_modifier, mask): (bool, bool),
    (held, passed): (&AtomicBool, &AtomicBool),
    source: Source,
) -> bool {
    let swallow = !lone_modifier;
    if down {
        if held.load(Ordering::Acquire) {
            return swallow; // Auto-repeat while held.
        }
        if passed.load(Ordering::Acquire) {
            return false; // Auto-repeat of a press we let through.
        }
        // The exact set of modifiers must be down, so Ctrl+Shift+Alt+Space
        // doesn't trigger a Ctrl+Shift+Space shortcut.
        if !lone_modifier && pressed_modifiers() != wanted {
            passed.store(true, Ordering::Release);
            return false;
        }
        held.store(true, Ordering::Release);
        // Before the press, so the mask key goes out before you can let go.
        if mask {
            post(AppEvent::MaskMenuKey);
        }
        post(AppEvent::ShortcutPressed(source, now()));
        return swallow;
    }
    if up {
        if held.swap(false, Ordering::AcqRel) {
            post(AppEvent::ShortcutReleased(source, now()));
            return swallow;
        }
        passed.store(false, Ordering::Release);
    }
    false
}

/// In the mouse picker, a key is what mouse software sent for an extra button.
fn record_mouse_key(key: u16, down: bool) -> bool {
    if !down || is_modifier(key) {
        return false;
    }
    post(AppEvent::Recorded(
        MouseShortcut::from_key(key, pressed_modifiers()).map(|s| s.label),
    ));
    true
}

fn handle_mouse(button: MouseButton, down: bool) -> bool {
    let code = button_code(button);
    if !down {
        // Swallow the release of a press we swallowed, whatever happened since.
        if MOUSE_SWALLOWED
            .compare_exchange(code, 0, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return false;
        }
        if MOUSE_HELD.swap(false, Ordering::AcqRel) {
            post(AppEvent::ShortcutReleased(Source::Mouse, now()));
        }
        return true;
    }
    // A click while a lone modifier is held, like Ctrl+click to select.
    if HELD.load(Ordering::Acquire)
        && SHORTCUT
            .try_lock()
            .is_ok_and(|s| s.as_ref().is_some_and(Shortcut::is_standalone_modifier))
    {
        post(AppEvent::HoldInterrupted);
    }
    match recording() {
        Record::Mouse => {
            // Plain left and right clicks still work, to click the picker's buttons.
            let modifiers = pressed_modifiers();
            if matches!(button, MouseButton::Left | MouseButton::Right) && modifiers == [false; 4] {
                return false;
            }
            post(AppEvent::Recorded(
                MouseShortcut::from_button(button, modifiers).map(|s| s.label),
            ));
            MOUSE_SWALLOWED.store(code, Ordering::Release);
            return true;
        }
        Record::Keyboard => return false,
        Record::Off => {}
    }
    let Ok(guard) = MOUSE.try_lock() else {
        return false;
    };
    let Some(shortcut) = guard.as_ref() else {
        return false;
    };
    let wanted = [shortcut.ctrl, shortcut.shift, shortcut.alt, shortcut.win];
    if shortcut.trigger != Trigger::Button(button) || pressed_modifiers() != wanted {
        return false;
    }
    MOUSE_SWALLOWED.store(code, Ordering::Release);
    MOUSE_HELD.store(true, Ordering::Release);
    if shortcut.alt || shortcut.win {
        post(AppEvent::MaskMenuKey);
    }
    post(AppEvent::ShortcutPressed(Source::Mouse, now()));
    true
}

fn button_code(button: MouseButton) -> u8 {
    match button {
        MouseButton::Left => 1,
        MouseButton::Right => 2,
        MouseButton::Middle => 3,
        MouseButton::Back => 4,
        MouseButton::Forward => 5,
    }
}

/// Records the next key, or key combination, for the shortcut picker.
fn record_key(key: u16, down: bool, up: bool) -> bool {
    let modifier = is_modifier(key);
    if down {
        if modifier {
            // Let modifiers through: they're part of a combination.
            LONE_MODIFIER.store(key, Ordering::Release);
            return false;
        }
        LONE_MODIFIER.store(0, Ordering::Release);
        post(AppEvent::Recorded(
            Shortcut::from_key(key, pressed_modifiers()).map(|s| s.label),
        ));
        return true; // Don't type it.
    }
    // A modifier, like LeftCtrl, pressed and released on its own.
    if up && modifier && LONE_MODIFIER.swap(0, Ordering::AcqRel) == key {
        post(AppEvent::Recorded(
            Shortcut::from_key(key, [false; 4]).map(|s| s.label),
        ));
    }
    false
}

fn pressed_modifiers() -> [bool; 4] {
    let pressed = |key: u16| unsafe { GetAsyncKeyState(key as i32) } as u16 & 0x8000 != 0;
    [
        pressed(VK_CONTROL),
        pressed(VK_SHIFT),
        pressed(VK_MENU),
        pressed(VK_LWIN) || pressed(VK_RWIN),
    ]
}
