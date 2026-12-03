//! Low-level keyboard and mouse hooks on their own thread. `RegisterHotKey`
//! can't be used for hold-to-talk because it never reports the key being
//! released, and it can't watch mouse buttons at all.
//!
//! The hooks swallow the shortcut's main key or mouse button (so Space doesn't
//! type a space, and a side button doesn't go Back in the browser) but let
//! modifiers through. While a dictation is active Escape is swallowed too and
//! reported as a cancel. While the shortcut picker is open, the next key or
//! button is recorded instead. Keys we inject ourselves are ignored. The
//! callbacks only check a few flags and queue an event: Windows removes hooks
//! that take too long.

use super::{AppEvent, post, util::now};
use presswrite::gesture::Source;
use presswrite::shortcut::{MouseButton, MouseShortcut, Shortcut, VK_ESCAPE};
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
    CallNextHookEx, DispatchMessageW, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_INJECTED,
    LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT, SetWindowsHookExW, TranslateMessage, WH_KEYBOARD_LL,
    WH_MOUSE_LL, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP,
    WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_XBUTTONDOWN, WM_XBUTTONUP,
};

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
static CANCEL_ARMED: AtomicBool = AtomicBool::new(false);
static ACCEPT_INJECTED: AtomicBool = AtomicBool::new(false);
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

/// For automated tests, which can only press the shortcut with SendInput.
pub fn accept_injected_keys() {
    ACCEPT_INJECTED.store(true, Ordering::Release);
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
        if info.flags & LLKHF_INJECTED == 0 || ACCEPT_INJECTED.load(Ordering::Acquire) {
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
            if (info.flags & LLMHF_INJECTED == 0 || ACCEPT_INJECTED.load(Ordering::Acquire))
                && handle_mouse(button, down)
            {
                return 1; // Swallow the click.
            }
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

fn handle(key: u16, down: bool, up: bool) -> bool {
    match recording() {
        Record::Keyboard => return record_key(key, down, up),
        Record::Mouse => return false,
        Record::Off => {}
    }
    if down && key == VK_ESCAPE && CANCEL_ARMED.load(Ordering::Acquire) {
        post(AppEvent::CancelPressed);
        return true;
    }
    let Ok(guard) = SHORTCUT.try_lock() else {
        return false;
    };
    let Some(shortcut) = guard.as_ref() else {
        return false;
    };
    if key != shortcut.key {
        return false;
    }
    if down {
        if HELD.load(Ordering::Acquire) {
            return true; // Auto-repeat while held.
        }
        if PASSED.load(Ordering::Acquire) {
            return false; // Auto-repeat of a press we let through.
        }
        if !modifiers_match(shortcut) {
            PASSED.store(true, Ordering::Release);
            return false;
        }
        HELD.store(true, Ordering::Release);
        // Before the press, so the mask key goes out before you can let go
        // of the modifiers.
        if shortcut.has_modifiers() {
            post(AppEvent::MaskMenuKey);
        }
        post(AppEvent::ShortcutPressed(Source::Keyboard, now()));
        return true;
    }
    if up {
        if HELD.swap(false, Ordering::AcqRel) {
            post(AppEvent::ShortcutReleased(Source::Keyboard, now()));
            return true;
        }
        PASSED.store(false, Ordering::Release);
    }
    false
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
    if button != shortcut.button || pressed_modifiers() != wanted {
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
    let modifier = matches!(key, 0x10..=0x12 | 0xA0..=0xA5 | 0x5B | 0x5C);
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
    // RightCtrl, RightAlt or RightShift pressed and released on its own.
    if up
        && modifier
        && LONE_MODIFIER.swap(0, Ordering::AcqRel) == key
        && matches!(key, 0xA1 | 0xA3 | 0xA5)
    {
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

/// The exact set of modifiers must be down, so Ctrl+Shift+Alt+Space doesn't
/// trigger a Ctrl+Shift+Space shortcut.
fn modifiers_match(shortcut: &Shortcut) -> bool {
    // A key like RightAlt can't have modifiers. On AltGr layouts Windows also
    // sends a fake Ctrl with it, which mustn't stop it from working.
    if shortcut.is_standalone_modifier() {
        return true;
    }
    pressed_modifiers() == [shortcut.ctrl, shortcut.shift, shortcut.alt, shortcut.win]
}
