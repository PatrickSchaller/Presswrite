//! Puts the transcript where the cursor is, the way you'd do it by hand:
//! copy, then Ctrl+V. This works in nearly every app, including browsers,
//! Electron apps and terminals.
//!
//! The window in front is recorded when you press the shortcut. If you've
//! switched to another window by the time the text is ready, the text is only
//! copied, so it never lands somewhere you didn't intend. Clicking into
//! another field of the same window is fine: the text goes where your cursor
//! is. (Comparing the focused control too was stricter than useful, and
//! copied instead of pasting in apps like Claude.) Ported from the routing in
//! `Sources/Insertion.swift`.

use super::{AppEvent, MAIN_WINDOW, post, util::wide};
use std::ffi::c_void;
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, GlobalFree, HANDLE, HWND};
use windows_sys::Win32::Security::{
    GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
    GetClipboardFormatNameW, GetClipboardSequenceNumber, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData,
};
use windows_sys::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows_sys::Win32::System::Ole::{
    CF_BITMAP, CF_DSPBITMAP, CF_DSPENHMETAFILE, CF_DSPMETAFILEPICT, CF_ENHMETAFILE, CF_GDIOBJFIRST,
    CF_GDIOBJLAST, CF_METAFILEPICT, CF_OWNERDISPLAY, CF_PALETTE, CF_UNICODETEXT,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC,
    MapVirtualKeyW, SendInput, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT, VK_V,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ES_PASSWORD, GUITHREADINFO, GWL_STYLE, GetClassNameW, GetForegroundWindow, GetGUIThreadInfo,
    GetWindowLongW, GetWindowThreadProcessId,
};

/// Where the cursor was when you pressed the shortcut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    window: usize,
    focus: usize,
    process: u32,
}

impl Target {
    pub fn current() -> Option<Self> {
        unsafe {
            let window = GetForegroundWindow();
            if window.is_null() {
                return None;
            }
            let mut process = 0;
            let thread = GetWindowThreadProcessId(window, &mut process);
            if process == GetCurrentProcessId() {
                return None; // Our own tray menu or message box.
            }
            let mut info: GUITHREADINFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
            let focus = if GetGUIThreadInfo(thread, &mut info) != 0 {
                info.hwndFocus as usize
            } else {
                0
            };
            Some(Self {
                window: window as usize,
                focus,
                process,
            })
        }
    }

    /// The same window is still in front.
    fn in_front(&self) -> bool {
        Self::current().is_some_and(|now| now.window == self.window)
    }

    /// The app's file name, such as notepad.exe, for the log.
    pub fn app_name(&self) -> String {
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, self.process);
            if process.is_null() {
                return format!("process {}", self.process);
            }
            let mut buffer = [0u16; 1024];
            let mut size = buffer.len() as u32;
            let ok = QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_WIN32,
                buffer.as_mut_ptr(),
                &mut size,
            );
            CloseHandle(process);
            if ok == 0 {
                return format!("process {}", self.process);
            }
            let path = String::from_utf16_lossy(&buffer[..size as usize]);
            path.rsplit('\\').next().unwrap_or_default().to_string()
        }
    }
}

/// The clipboard as it was when you pressed the shortcut. Taken on a
/// background thread while you talk, so pasting isn't held up by copying a
/// large image or spreadsheet. `None` inside means restoring is off.
pub type Saved = Arc<OnceLock<Option<Arc<Snapshot>>>>;

/// Starts saving the clipboard, if `restore_clipboard` is on.
pub fn save_clipboard(restore_clipboard: bool) -> Saved {
    let saved: Saved = Arc::default();
    if restore_clipboard {
        let slot = saved.clone();
        std::thread::spawn(move || {
            let _ = slot.set(Snapshot::take().map(Arc::new));
        });
    } else {
        let _ = saved.set(None);
    }
    saved
}

/// Inserts on a background thread and reports back with `AppEvent::Delivered`.
pub fn deliver(id: u64, text: String, target: Option<Target>, saved: Saved) {
    std::thread::spawn(move || {
        let (message, restore) = insert(&text, target, &saved);
        let at = Instant::now();
        if let Some((previous, ours)) = restore {
            // Give the app time to read the clipboard before putting yours back,
            // and leave it alone if anything else has written to it since.
            std::thread::sleep(Duration::from_millis(800));
            if unsafe { GetClipboardSequenceNumber() } == ours {
                previous.restore();
            }
        }
        post(AppEvent::Delivered { id, message, at });
    });
}

/// The clipboard to put back after pasting, and the clipboard's sequence
/// number right after the dictation was written to it.
type Restore = Option<(Arc<Snapshot>, u32)>;

fn insert(text: &str, target: Option<Target>, saved: &Saved) -> (String, Restore) {
    let Some(target) = target else {
        return (copy_only(text, "No text field was focused"), None);
    };
    if is_password_field(target.focus as HWND) {
        return ("Password field · nothing inserted".into(), None);
    }
    if is_elevated(target.process) && !is_elevated(unsafe { GetCurrentProcessId() }) {
        // Windows blocks simulated keys into apps running as administrator.
        return (copy_only(text, "That app runs as administrator"), None);
    }
    // Shift, Alt or Win still held from the shortcut would turn Ctrl+V into
    // another command. Wait for them to come up.
    if !wait_for_modifiers_released(Duration::from_secs(2)) {
        return (copy_only(text, "Shortcut keys still held"), None);
    }
    if !target.in_front() {
        return (copy_only(text, "Window changed"), None);
    }

    // Saving a big clipboard can take a moment: wait rather than compete for it.
    let deadline = Instant::now() + Duration::from_secs(2);
    while saved.get().is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    let previous = match saved.get() {
        Some(None) => None, // Restoring is off.
        // Saved while you talked, and nothing has changed the clipboard since.
        Some(Some(snapshot)) if snapshot.is_current() => Some(snapshot.clone()),
        // Still saving, or changed since: save it now.
        _ => Snapshot::take().map(Arc::new),
    }
    .filter(|snapshot| !snapshot.formats.is_empty());
    if !write_clipboard_text(text) {
        return ("Clipboard busy · try again".into(), None);
    }
    let ours = unsafe { GetClipboardSequenceNumber() };
    if !target.in_front() {
        return ("Window changed · copied, press Ctrl+V".into(), None);
    }
    if !send_paste() {
        return ("Paste was blocked · copied, press Ctrl+V".into(), None);
    }
    ("Inserted".into(), previous.map(|previous| (previous, ours)))
}

fn copy_only(text: &str, reason: &str) -> String {
    if write_clipboard_text(text) {
        format!("{reason} · copied, press Ctrl+V")
    } else {
        format!("{reason} · clipboard busy")
    }
}

fn key_down(key: u16) -> bool {
    unsafe { GetAsyncKeyState(key as i32) as u16 & 0x8000 != 0 }
}

fn wait_for_modifiers_released(limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    loop {
        if ![VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN]
            .into_iter()
            .any(key_down)
        {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

/// A key event with its scan code filled in, which some apps (remote
/// desktops, virtual machines, terminals) read instead of the key code.
fn key_input(vk: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16,
                dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                // So the hooks know Presswrite sent it.
                dwExtraInfo: super::hook::INJECTED,
            },
        },
    }
}

fn send_paste() -> bool {
    let key = key_input;
    // If you're still holding Ctrl, don't release it for you.
    let ctrl_held = key_down(VK_CONTROL);
    let mut inputs = Vec::with_capacity(4);
    if !ctrl_held {
        inputs.push(key(VK_CONTROL, false));
    }
    inputs.push(key(VK_V, false));
    inputs.push(key(VK_V, true));
    if !ctrl_held {
        inputs.push(key(VK_CONTROL, true));
    }
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    sent as usize == inputs.len()
}

/// Sends a key with no meaning (0xE8 is unassigned) so a lone Alt or Win
/// release doesn't activate the menu bar or Start.
pub fn send_menu_mask() {
    let inputs = [key_input(0xE8, false), key_input(0xE8, true)];
    unsafe { SendInput(2, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
}

fn is_password_field(focus: HWND) -> bool {
    if focus.is_null() {
        return false;
    }
    let mut class = [0u16; 32];
    let length = unsafe { GetClassNameW(focus, class.as_mut_ptr(), class.len() as i32) };
    let class = String::from_utf16_lossy(&class[..length.max(0) as usize]);
    let style = unsafe { GetWindowLongW(focus, GWL_STYLE) } as u32;
    class.eq_ignore_ascii_case("Edit") && style & ES_PASSWORD as u32 != 0
}

fn is_elevated(process: u32) -> bool {
    unsafe {
        let own = process == GetCurrentProcessId();
        let handle = if own {
            GetCurrentProcess()
        } else {
            OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process)
        };
        if handle.is_null() {
            return false;
        }
        let mut token: HANDLE = std::ptr::null_mut();
        let mut elevated = false;
        if OpenProcessToken(handle, TOKEN_QUERY, &mut token) != 0 {
            let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
            let mut size = 0;
            if GetTokenInformation(
                token,
                TokenElevation,
                &mut elevation as *mut _ as *mut c_void,
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut size,
            ) != 0
            {
                elevated = elevation.TokenIsElevated != 0;
            }
            CloseHandle(token);
        }
        if !own {
            CloseHandle(handle);
        }
        elevated
    }
}

/// The clipboard can be briefly held by another app; retry for a moment.
/// It's opened for the app's main window: with no window, Windows documents
/// that writing to it can fail.
fn open_clipboard() -> bool {
    let owner = MAIN_WINDOW.load(Ordering::Acquire);
    for _ in 0..20 {
        if unsafe { OpenClipboard(owner) } != 0 {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

/// Everything on the clipboard: text, images, files, rich text, and any
/// other format kept in memory. Formats held as GDI handles (old-style
/// bitmaps and metafiles) are skipped; Windows recreates a bitmap from its
/// DIB form.
pub struct Snapshot {
    formats: Vec<(u32, Vec<u8>)>,
    sequence: u32,
}

/// Formats past this many bytes in total are left out, so a huge copy
/// can't use up memory. The text is usually among the formats that fit.
const SNAPSHOT_LIMIT: usize = 64 << 20;

impl Snapshot {
    pub fn take() -> Option<Self> {
        unsafe {
            let sequence = GetClipboardSequenceNumber();
            if !open_clipboard() {
                return None;
            }
            let mut formats = Vec::new();
            let mut total = 0;
            let mut format = 0;
            loop {
                format = EnumClipboardFormats(format);
                if format == 0 {
                    break;
                }
                if !in_memory(format) || refers_to_source(format) {
                    continue;
                }
                let handle = GetClipboardData(format);
                if handle.is_null() {
                    continue;
                }
                let size = GlobalSize(handle);
                if size == 0 || total + size > SNAPSHOT_LIMIT {
                    continue;
                }
                let data = GlobalLock(handle) as *const u8;
                if data.is_null() {
                    continue;
                }
                formats.push((format, std::slice::from_raw_parts(data, size).to_vec()));
                GlobalUnlock(handle);
                total += size;
            }
            CloseClipboard();
            Some(Self { formats, sequence })
        }
    }

    /// Nothing has written to the clipboard since this was taken.
    fn is_current(&self) -> bool {
        unsafe { GetClipboardSequenceNumber() == self.sequence }
    }

    fn restore(&self) -> bool {
        unsafe {
            if !open_clipboard() {
                return false;
            }
            EmptyClipboard();
            for (format, data) in &self.formats {
                set_bytes(*format, data);
            }
            exclude_from_history();
            CloseClipboard();
            true
        }
    }
}

/// OLE's own formats point back at the app that copied, rather than holding
/// the data, so they aren't put back. The text, image and file formats are.
fn refers_to_source(format: u32) -> bool {
    if format < 0xC000 {
        return false; // Only registered formats have names.
    }
    let mut name = [0u16; 64];
    let length = unsafe { GetClipboardFormatNameW(format, name.as_mut_ptr(), name.len() as i32) };
    let name = String::from_utf16_lossy(&name[..length.max(0) as usize]);
    [
        "DataObject",
        "Ole Private Data",
        "Embed Source",
        "Link Source",
        "Object Descriptor",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
}

/// Clipboard formats stored as memory rather than GDI handles.
fn in_memory(format: u32) -> bool {
    !matches!(
        format as u16,
        CF_BITMAP
            | CF_METAFILEPICT
            | CF_PALETTE
            | CF_ENHMETAFILE
            | CF_OWNERDISPLAY
            | CF_DSPBITMAP
            | CF_DSPMETAFILEPICT
            | CF_DSPENHMETAFILE
            | CF_GDIOBJFIRST..=CF_GDIOBJLAST
    )
}

/// Writes text and asks Windows to keep it out of clipboard history and
/// cloud sync, so dictations don't pile up in Win+V.
pub fn write_clipboard_text(text: &str) -> bool {
    let bytes: Vec<u8> = wide(text).iter().flat_map(|c| c.to_le_bytes()).collect();
    unsafe {
        if !open_clipboard() {
            return false;
        }
        EmptyClipboard();
        let ok = set_bytes(CF_UNICODETEXT as u32, &bytes);
        if ok {
            exclude_from_history();
        }
        CloseClipboard();
        ok
    }
}

/// Asks Windows to keep the clipboard's contents out of clipboard history
/// (Win+V) and cloud sync. Call with the clipboard open.
unsafe fn exclude_from_history() {
    unsafe {
        let exclude =
            RegisterClipboardFormatW(wide("ExcludeClipboardContentFromMonitorProcessing").as_ptr());
        let history = RegisterClipboardFormatW(wide("CanIncludeInClipboardHistory").as_ptr());
        let cloud = RegisterClipboardFormatW(wide("CanUploadToCloudClipboard").as_ptr());
        set_bytes(exclude, &[0, 0]);
        set_bytes(history, &[0; 4]); // DWORD 0
        set_bytes(cloud, &[0; 4]);
    }
}

/// Puts a copy of `data` on the open clipboard.
unsafe fn set_bytes(format: u32, data: &[u8]) -> bool {
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, data.len().max(1));
        if memory.is_null() {
            return false;
        }
        let pointer = GlobalLock(memory) as *mut u8;
        if pointer.is_null() {
            GlobalFree(memory);
            return false;
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), pointer, data.len());
        GlobalUnlock(memory);
        if SetClipboardData(format, memory).is_null() {
            GlobalFree(memory);
            return false;
        }
        true // The clipboard owns the memory now.
    }
}
