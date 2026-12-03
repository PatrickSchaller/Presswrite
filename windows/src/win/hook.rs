//! A low-level keyboard hook on its own thread. `RegisterHotKey` can't be
//! used for hold-to-talk because it never reports the key being released.
//!
//! The hook swallows the shortcut's main key (so Space doesn't type a space)
//! but lets modifiers through. While a dictation is active it also swallows
//! Escape and reports it as a cancel. Keys we inject ourselves are ignored.
//! The callback only checks a few flags and queues an event: Windows removes
//! hooks that take too long.

use super::{AppEvent, post, util::now};
use presswrite::shortcut::{Shortcut, VK_ESCAPE};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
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
    CallNextHookEx, DispatchMessageW, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG,
    SetWindowsHookExW, TranslateMessage, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN,
    WM_SYSKEYUP,
};

static SHORTCUT: Mutex<Option<Shortcut>> = Mutex::new(None);
static HELD: AtomicBool = AtomicBool::new(false);
/// The shortcut's key went down without the right modifiers and was let
/// through, so its repeats and release must be let through too.
static PASSED: AtomicBool = AtomicBool::new(false);
static CANCEL_ARMED: AtomicBool = AtomicBool::new(false);
static ACCEPT_INJECTED: AtomicBool = AtomicBool::new(false);

pub fn set_shortcut(shortcut: Shortcut) {
    *SHORTCUT.lock().unwrap() = Some(shortcut);
    HELD.store(false, Ordering::Release);
    PASSED.store(false, Ordering::Release);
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
        .name("presswrite-keyboard".into())
        .spawn(move || unsafe {
            // Windows drops a hook that answers too slowly, and Whisper keeps
            // the other cores busy while it transcribes.
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
            let hook = SetWindowsHookExW(
                WH_KEYBOARD_LL,
                Some(keyboard),
                GetModuleHandleW(std::ptr::null()),
                0,
            );
            let _ = ready.send(!hook.is_null());
            if hook.is_null() {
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
        _ => Err("Windows didn’t allow the keyboard shortcut hook.".into()),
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

fn handle(key: u16, down: bool, up: bool) -> bool {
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
        post(AppEvent::ShortcutPressed(now()));
        return true;
    }
    if up {
        if HELD.swap(false, Ordering::AcqRel) {
            post(AppEvent::ShortcutReleased(now()));
            return true;
        }
        PASSED.store(false, Ordering::Release);
    }
    false
}

/// The exact set of modifiers must be down, so Ctrl+Shift+Alt+Space doesn't
/// trigger a Ctrl+Shift+Space shortcut.
fn modifiers_match(shortcut: &Shortcut) -> bool {
    // A key like RightAlt can't have modifiers. On AltGr layouts Windows also
    // sends a fake Ctrl with it, which mustn't stop it from working.
    if shortcut.is_standalone_modifier() {
        return true;
    }
    let pressed = |key: u16| unsafe { GetAsyncKeyState(key as i32) } as u16 & 0x8000 != 0;
    pressed(VK_CONTROL) == shortcut.ctrl
        && pressed(VK_SHIFT) == shortcut.shift
        && pressed(VK_MENU) == shortcut.alt
        && (pressed(VK_LWIN) || pressed(VK_RWIN)) == shortcut.win
}
