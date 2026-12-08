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
//!
//! Your clipboard comes back once the app has read the text. The text goes on
//! the clipboard as a promise (delayed rendering): Windows asks Presswrite for
//! it when an app reads it, which says the paste happened. With `insert =
//! "type"`, the text is typed instead and the clipboard isn't touched.

use super::caret::{self, Reading};
use super::{AppEvent, MAIN_WINDOW, post, util::wide};
use presswrite::format;
use presswrite::text::fit;
use std::ffi::c_void;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, GlobalFree, HANDLE, HWND};
use windows_sys::Win32::Security::{
    GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
    GetClipboardFormatNameW, GetClipboardSequenceNumber, GetOpenClipboardWindow, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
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
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, MapVirtualKeyW, SendInput, VK_CONTROL, VK_LWIN, VK_MENU,
    VK_RETURN, VK_RWIN, VK_SHIFT, VK_V,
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

pub struct Options {
    /// `insert = "type"`: type the text where that works, instead of pasting.
    pub types: bool,
    pub trailing_space: bool,
    /// `learn_fixes`: watch the text after it goes in, to learn a name you fix.
    pub learn: bool,
}

/// Inserts on a background thread and reports back with `AppEvent::Delivered`
/// as soon as the text is in. Your clipboard comes back after that, once the
/// app has read the text.
pub fn deliver(
    id: u64,
    text: String,
    target: Option<Target>,
    saved: Saved,
    field: Reading,
    options: Options,
) {
    std::thread::spawn(move || {
        let message = insert(id, &text, target, &saved, &field, &options);
        if options.learn && (message == "Inserted" || message == "Typed") {
            // The text as it went in, fitted the same way `insert` did.
            let context = caret::wait(&field, Duration::ZERO).context;
            caret::watch(id, fit(&text, context.as_ref(), options.trailing_space));
        }
        post(AppEvent::Delivered {
            id,
            message,
            at: Instant::now(),
        });
        restore_when_read(id);
    });
}

fn insert(
    id: u64,
    text: &str,
    target: Option<Target>,
    saved: &Saved,
    field: &Reading,
    options: &Options,
) -> String {
    // Copied text is pasted somewhere else by hand, so it isn't fitted.
    let plain = fit(text, None, options.trailing_space);
    let Some(target) = target else {
        return copy_only(&plain, "No text field was focused");
    };
    // Read while you talked; usually long done.
    let field = caret::wait(field, Duration::from_millis(300));
    if field.password || is_password_field(target.focus as HWND) {
        return "Password field · nothing inserted".into();
    }
    let text = fit(text, field.context.as_ref(), options.trailing_space);
    if is_elevated(target.process) && !is_elevated(unsafe { GetCurrentProcessId() }) {
        // Windows blocks simulated keys into apps running as administrator.
        return copy_only(&plain, "That app runs as administrator");
    }
    // Shift, Alt or Win still held from the shortcut would turn Ctrl+V into
    // another command. Wait for them to come up.
    if !wait_for_released(&[VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN], Duration::from_secs(2)) {
        return copy_only(&plain, "Shortcut keys still held");
    }
    if !target.in_front() {
        return copy_only(&plain, "Window changed");
    }
    // Typed letters with Ctrl held would be shortcuts, so wait for it too.
    if options.types
        && types_into(&target, &text)
        && wait_for_released(&[VK_CONTROL], Duration::from_secs(1))
        && target.in_front()
        && type_text(&text)
    {
        return "Typed".into();
    }

    // An earlier paste may still be waiting to put your clipboard back. Do
    // that now, so that's what is saved below.
    settle();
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
    let written = match previous {
        Some(previous) => promise(id, &text, previous, target.process),
        None => write_clipboard_text(&text),
    };
    if !written {
        return "Clipboard busy · try again".into();
    }
    if !target.in_front() {
        keep(&text);
        return "Window changed · copied, press Ctrl+V".into();
    }
    if !send_paste() {
        keep(&text);
        return "Paste was blocked · copied, press Ctrl+V".into();
    }
    "Inserted".into()
}

/// A paste waiting to put your clipboard back.
struct Pending {
    id: u64,
    /// The text in each clipboard format it's offered in.
    formats: Vec<(u32, Vec<u8>)>,
    previous: Arc<Snapshot>,
    /// The app the text was pasted into.
    target: u32,
    since: Instant,
    /// The clipboard's sequence number with the text on it. If it changes,
    /// something else was copied, and that's left alone.
    sequence: Option<u32>,
    /// When the text was first read, and by which process.
    read: Option<(Instant, u32)>,
}

impl Pending {
    fn due(&self) -> bool {
        let waited = self.since.elapsed();
        match self.read {
            // The app you dictated into has the text. A moment more in case it
            // reads the clipboard twice.
            Some((at, reader)) if reader == self.target => {
                at.elapsed() >= Duration::from_millis(250)
            }
            // Something else read it first, like a clipboard manager, so the
            // app's own read can't be seen. Wait as long as Presswrite always did.
            Some(_) => waited >= Duration::from_millis(800),
            // Not read yet: a busy app can take a while to get to the Ctrl+V.
            None => waited >= Duration::from_secs(5),
        }
    }
}

static PENDING: Mutex<Option<Pending>> = Mutex::new(None);

fn pending() -> MutexGuard<'static, Option<Pending>> {
    PENDING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Puts `text` on the clipboard as a promise: Windows asks for the text
/// (`render`) only when an app reads it.
fn promise(id: u64, text: &str, previous: Arc<Snapshot>, target: u32) -> bool {
    let formats = clipboard_formats(text);
    // Each promised format bumps the clipboard's sequence number when it's
    // read, and new Outlook (WebView2) drops a paste whose number changed
    // between reading the HTML and the text. So a list goes on whole, and
    // your clipboard comes back after `due`'s 5 s instead of on the read.
    // ponytail: render every format on the first read if 5 s ever bothers you.
    let offered: Vec<(u32, Option<Vec<u8>>)> = formats
        .iter()
        .map(|(format, data)| (*format, (formats.len() > 1).then(|| data.clone())))
        .collect();
    // In place before the clipboard changes, since an app may read it at once.
    *pending() = Some(Pending {
        id,
        formats,
        previous,
        target,
        since: Instant::now(),
        sequence: None,
        read: None,
    });
    unsafe {
        if !open_clipboard() {
            *pending() = None;
            return false;
        }
        EmptyClipboard();
        for (format, data) in offered {
            match data {
                Some(data) => {
                    set_bytes(format, &data);
                }
                None => {
                    SetClipboardData(format, std::ptr::null_mut());
                }
            }
        }
        exclude_from_history();
        CloseClipboard();
        let sequence = GetClipboardSequenceNumber();
        if let Some(pending) = pending().as_mut().filter(|p| p.id == id) {
            // `render` may already have run and recorded a newer one.
            pending.sequence.get_or_insert(sequence);
        }
    }
    true
}

/// The main window's WM_RENDERFORMAT: an app is reading the promised text.
/// The reader has the clipboard open, so this only hands the text over.
pub fn render(format: u32) {
    let mut pending = pending();
    let Some(pending) = pending.as_mut() else {
        return;
    };
    let Some((_, data)) = pending.formats.iter().find(|(offered, _)| *offered == format) else {
        return;
    };
    unsafe {
        set_bytes(format, data);
        let window = GetOpenClipboardWindow();
        let mut reader = 0;
        if !window.is_null() {
            GetWindowThreadProcessId(window, &mut reader);
        }
        pending.read.get_or_insert((Instant::now(), reader));
        pending.sequence = Some(GetClipboardSequenceNumber());
    }
}

/// Waits until the app has read the text, then puts your clipboard back.
fn restore_when_read(id: u64) {
    loop {
        std::thread::sleep(Duration::from_millis(25));
        let due = match pending().as_ref() {
            Some(pending) if pending.id == id => pending.due(),
            _ => return, // Nothing to put back, or it's done.
        };
        if due && settle() {
            return;
        }
    }
}

/// Puts your clipboard back now if a paste is waiting to, unless something
/// else was copied since. Returns false if the clipboard was busy.
pub fn settle() -> bool {
    if pending().is_none() {
        return true;
    }
    unsafe {
        // While it's open, no app can be partway through reading the text.
        if !open_clipboard() {
            return false;
        }
        let taken = pending().take();
        if let Some(pending) = taken
            && pending.sequence == Some(GetClipboardSequenceNumber())
        {
            EmptyClipboard();
            for (format, data) in &pending.previous.formats {
                set_bytes(*format, data);
            }
            exclude_from_history();
        }
        CloseClipboard();
    }
    true
}

/// Leaves `text` on the clipboard for you to paste, instead of a promise
/// that's about to be replaced by your old clipboard.
fn keep(text: &str) {
    pending().take();
    write_clipboard_text(text);
}

/// Typing works in most apps. Remote desktops can drop or repeat typed
/// letters, a terminal would run each line as it's typed, and long text types
/// slowly, so those are pasted.
fn types_into(target: &Target, text: &str) -> bool {
    const REMOTE: &[&str] = &[
        "mstsc.exe",
        "msrdc.exe",
        "vmconnect.exe",
        "wfica32.exe",
        "cdviewer.exe",
        "vmware-view.exe",
    ];
    // Windows Terminal, the classic console, and common others.
    const TERMINALS: &[&str] = &[
        "CASCADIA_HOSTING_WINDOW_CLASS",
        "ConsoleWindowClass",
        "mintty",
        "org.wezfurlong.wezterm",
        "Alacritty",
    ];
    let app = target.app_name().to_lowercase();
    let class = class_name(target.window as HWND);
    // A typed line break is Enter, which sends the message in a chat app.
    text.chars().count() <= 1000
        && !text.contains('\n')
        && !REMOTE.contains(&app.as_str())
        && !TERMINALS.iter().any(|t| class.eq_ignore_ascii_case(t))
}

/// Types `text` as Unicode keystrokes. False if Windows took none of them,
/// as happens when the app is protected from simulated input.
fn type_text(text: &str) -> bool {
    let mut inputs = Vec::new();
    for unit in text.encode_utf16() {
        match unit {
            0x0D => {} // The \n after it is the Enter.
            0x0A => inputs.extend([key_input(VK_RETURN, false), key_input(VK_RETURN, true)]),
            _ => {
                for up in [false, true] {
                    inputs.push(INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: 0,
                                wScan: unit,
                                dwFlags: KEYEVENTF_UNICODE | if up { KEYEVENTF_KEYUP } else { 0 },
                                time: 0,
                                dwExtraInfo: super::hook::INJECTED,
                            },
                        },
                    });
                }
            }
        }
    }
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    sent > 0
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

fn wait_for_released(keys: &[u16], limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    loop {
        if !keys.iter().copied().any(key_down) {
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
    let class = class_name(focus);
    let style = unsafe { GetWindowLongW(focus, GWL_STYLE) } as u32;
    class.eq_ignore_ascii_case("Edit") && style & ES_PASSWORD as u32 != 0
}

fn class_name(window: HWND) -> String {
    let mut class = [0u16; 64];
    let length = unsafe { GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) };
    String::from_utf16_lossy(&class[..length.max(0) as usize])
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

/// The text as the clipboard holds it: Unicode text, and HTML too when it
/// has a list, so Outlook, Teams and browsers paste real bullets.
fn clipboard_formats(text: &str) -> Vec<(u32, Vec<u8>)> {
    // Windows text ends its lines with \r\n; some apps show a lone \n as nothing.
    let windows_text = text.replace('\n', "\r\n");
    let mut formats = vec![(
        CF_UNICODETEXT as u32,
        wide(&windows_text).iter().flat_map(|c| c.to_le_bytes()).collect(),
    )];
    if let Some(fragment) = format::html(text) {
        let html = unsafe { RegisterClipboardFormatW(wide("HTML Format").as_ptr()) };
        let mut bytes = format::clipboard_html(&fragment).into_bytes();
        bytes.push(0);
        formats.push((html, bytes));
    }
    formats
}

/// Writes text and asks Windows to keep it out of clipboard history and
/// cloud sync, so dictations don't pile up in Win+V.
pub fn write_clipboard_text(text: &str) -> bool {
    let formats = clipboard_formats(text);
    unsafe {
        if !open_clipboard() {
            return false;
        }
        EmptyClipboard();
        let ok = formats
            .iter()
            .all(|(format, data)| set_bytes(*format, data));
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
