//! The shortcut picker: a small window where you press the keys or click the
//! mouse button you want, like the Mac app's. The hooks record it (see
//! `hook::record`); this window only shows what was recorded and reports
//! which button you clicked with `AppEvent::Picked`.
//!
//! It follows the Windows light or dark app setting, with Windows 11 colors:
//! a heading, gray instructions, the shortcut on a rounded card, and the
//! buttons at the bottom. The app manifest (see `build.rs`) gives the buttons
//! their modern look.

use super::util::wide;
use super::{AppEvent, post};
use std::cell::Cell;
use std::sync::Once;
use windows_sys::Win32::Foundation::{
    COLORREF, ERROR_SUCCESS, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CLEARTYPE_QUALITY, CreateFontW, CreatePen, CreateSolidBrush, DEFAULT_CHARSET,
    DeleteObject, EndPaint, FW_NORMAL, FW_SEMIBOLD, FillRect, GetMonitorInfoW, HBRUSH, HDC, HFONT,
    MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint, PAINTSTRUCT, PS_SOLID, RoundRect,
    SelectObject, SetBkColor, SetTextColor,
};
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows_sys::Win32::UI::Controls::SetWindowTheme;
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect,
    GetDlgCtrlID, HMENU, LoadIconW, RegisterClassW, SW_SHOWNORMAL, SWP_NOZORDER, SendMessageW,
    SetForegroundWindow, SetWindowPos, SetWindowTextW, ShowWindow, WM_CLOSE, WM_COMMAND,
    WM_CTLCOLORBTN, WM_CTLCOLORSTATIC, WM_ERASEBKGND, WM_PAINT, WM_SETFONT, WNDCLASSW, WS_CAPTION,
    WS_CHILD, WS_EX_TOPMOST, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Keyboard,
    Mouse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Save,
    /// "Use Default" for the keyboard, "Turn Off" for the mouse.
    Reset,
    Cancel,
}

// Static control styles (windows-sys has them under SystemServices).
const SS_CENTER: u32 = 0x1;
const SS_CENTERIMAGE: u32 = 0x200;

const SAVE: usize = 1;
const RESET: usize = 2;
const CANCEL: usize = 3;
const HEADING: usize = 10;
const INSTRUCTIONS: usize = 11;
const SHOWN: usize = 12;

// Layout, in pixels at 100% scaling.
const WIDTH: f32 = 460.0;
const PAD: f32 = 24.0;
const CARD_TOP: f32 = 112.0;
const CARD_HEIGHT: f32 = 64.0;
const BUTTONS_TOP: f32 = CARD_TOP + CARD_HEIGHT + 24.0;
const BUTTON: (f32, f32) = (100.0, 32.0);
const HEIGHT: f32 = BUTTONS_TOP + BUTTON.1 + PAD;

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}

/// Windows 11's colors for a window, its secondary text, and a card.
#[derive(Clone, Copy)]
struct Palette {
    dark: bool,
    background: COLORREF,
    text: COLORREF,
    muted: COLORREF,
    card: COLORREF,
    border: COLORREF,
}

const LIGHT: Palette = Palette {
    dark: false,
    background: rgb(243, 243, 243),
    text: rgb(26, 26, 26),
    muted: rgb(96, 96, 96),
    card: rgb(255, 255, 255),
    border: rgb(229, 229, 229),
};

const DARK: Palette = Palette {
    dark: true,
    background: rgb(32, 32, 32),
    text: rgb(255, 255, 255),
    muted: rgb(200, 200, 200),
    card: rgb(43, 43, 43),
    border: rgb(58, 58, 58),
};

/// What the window procedure needs to paint. Only the main thread opens a
/// picker, and only one at a time.
#[derive(Clone, Copy)]
struct Theme {
    palette: Palette,
    background: HBRUSH,
    card: HBRUSH,
    scale: f32,
}

thread_local! {
    static THEME: Cell<Option<Theme>> = const { Cell::new(None) };
}

/// Whether Windows is set to dark mode for apps.
pub fn dark_mode() -> bool {
    let mut light: u32 = 1;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").as_ptr(),
            wide("AppsUseLightTheme").as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut light as *mut u32).cast(),
            &mut size,
        )
    };
    status == ERROR_SUCCESS && light == 0
}

pub struct Picker {
    window: HWND,
    shown: HWND,
    fonts: [HFONT; 3],
    brushes: [HBRUSH; 2],
    pub kind: Kind,
    /// The last shortcut recorded, as it's written in the settings file.
    pub selection: Option<String>,
}

impl Picker {
    pub fn open(instance: HINSTANCE, kind: Kind, current: &str) -> Self {
        static REGISTER: Once = Once::new();
        let class = wide("PresswritePicker");
        REGISTER.call_once(|| unsafe {
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(procedure);
            wc.hInstance = instance;
            wc.lpszClassName = class.as_ptr();
            // Resource id 1, the app icon (assets/presswrite.rc), as MAKEINTRESOURCE does.
            wc.hIcon = LoadIconW(instance, std::ptr::without_provenance(1));
            RegisterClassW(&wc);
        });
        let (title, instructions, reset) = match kind {
            Kind::Keyboard => (
                "Keyboard shortcut",
                "Press the keys you want, then click Save. For a modifier on its own, \
                 like Left Ctrl, press and release just that key.",
                "Use Default",
            ),
            Kind::Mouse => (
                "Mouse shortcut",
                "Click the mouse button you want, like a side button, then click Save. \
                 For a left or right click, hold Ctrl, Shift, Alt or Win.",
                "Turn Off",
            ),
        };
        let palette = if dark_mode() { DARK } else { LIGHT };
        unsafe {
            let window = CreateWindowExW(
                WS_EX_TOPMOST,
                class.as_ptr(),
                wide(&format!("Presswrite · {title}")).as_ptr(),
                WS_CAPTION | WS_SYSMENU,
                0,
                0,
                100,
                100,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            );
            if palette.dark {
                let on: i32 = 1;
                DwmSetWindowAttribute(
                    window,
                    DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                    (&on as *const i32).cast(),
                    std::mem::size_of::<i32>() as u32,
                );
            }
            let dpi = GetDpiForWindow(window).max(96);
            let scale = dpi as f32 / 96.0;
            let s = |v: f32| (v * scale).round() as i32;
            let brushes = [
                CreateSolidBrush(palette.background),
                CreateSolidBrush(palette.card),
            ];
            THEME.with(|theme| {
                theme.set(Some(Theme {
                    palette,
                    background: brushes[0],
                    card: brushes[1],
                    scale,
                }))
            });
            let font = |size: f32, weight| {
                CreateFontW(
                    -s(size),
                    0,
                    0,
                    0,
                    weight as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET as u32,
                    0,
                    0,
                    CLEARTYPE_QUALITY as u32,
                    0,
                    wide("Segoe UI").as_ptr(),
                )
            };
            let fonts = [
                font(14.0, FW_NORMAL),
                font(20.0, FW_SEMIBOLD),
                font(24.0, FW_SEMIBOLD),
            ];
            let child = |class: &str,
                         text: &str,
                         style: u32,
                         at: (f32, f32),
                         size: (f32, f32),
                         id: usize,
                         font: usize| {
                let control = CreateWindowExW(
                    0,
                    wide(class).as_ptr(),
                    wide(text).as_ptr(),
                    WS_CHILD | WS_VISIBLE | style,
                    s(at.0),
                    s(at.1),
                    s(size.0),
                    s(size.1),
                    window,
                    id as HMENU,
                    instance,
                    std::ptr::null(),
                );
                SendMessageW(control, WM_SETFONT, fonts[font] as WPARAM, 1);
                if class == "BUTTON" {
                    // Dark buttons in dark mode, as File Explorer has them.
                    let theme = if palette.dark {
                        "DarkMode_Explorer"
                    } else {
                        "Explorer"
                    };
                    SetWindowTheme(control, wide(theme).as_ptr(), std::ptr::null());
                }
                control
            };
            let inner = WIDTH - 2.0 * PAD;
            child(
                "STATIC",
                title,
                0,
                (PAD, PAD - 4.0),
                (inner, 30.0),
                HEADING,
                1,
            );
            child(
                "STATIC",
                instructions,
                0,
                (PAD, PAD + 34.0),
                (inner, 44.0),
                INSTRUCTIONS,
                0,
            );
            let shown = child(
                "STATIC",
                current,
                SS_CENTER | SS_CENTERIMAGE,
                (PAD + 1.0, CARD_TOP + 1.0),
                (inner - 2.0, CARD_HEIGHT - 2.0),
                SHOWN,
                2,
            );
            let push = WS_TABSTOP | BS_PUSHBUTTON as u32;
            let default = WS_TABSTOP | BS_DEFPUSHBUTTON as u32;
            let row = BUTTONS_TOP;
            let right = WIDTH - PAD - BUTTON.0;
            child("BUTTON", reset, push, (PAD, row), BUTTON, RESET, 0);
            child(
                "BUTTON",
                "Save",
                default,
                (right - BUTTON.0 - 8.0, row),
                BUTTON,
                SAVE,
                0,
            );
            child("BUTTON", "Cancel", push, (right, row), BUTTON, CANCEL, 0);

            // Size the outer window for that client area, near the top of the main screen.
            let mut frame = RECT {
                left: 0,
                top: 0,
                right: s(WIDTH),
                bottom: s(HEIGHT),
            };
            AdjustWindowRectExForDpi(&mut frame, WS_CAPTION | WS_SYSMENU, 0, WS_EX_TOPMOST, dpi);
            let (width, height) = (frame.right - frame.left, frame.bottom - frame.top);
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(
                MonitorFromPoint(Default::default(), MONITOR_DEFAULTTOPRIMARY),
                &mut info,
            );
            let area = info.rcWork;
            SetWindowPos(
                window,
                std::ptr::null_mut(),
                area.left + (area.right - area.left - width) / 2,
                area.top + (area.bottom - area.top - height) / 3,
                width,
                height,
                SWP_NOZORDER,
            );
            ShowWindow(window, SW_SHOWNORMAL);
            SetForegroundWindow(window);
            Self {
                window,
                shown,
                fonts,
                brushes,
                kind,
                selection: None,
            }
        }
    }

    /// Shows a recorded shortcut, or why it can't be used.
    pub fn recorded(&mut self, result: Result<String, String>) {
        let text = match result {
            Ok(label) => {
                let text = label.clone();
                self.selection = Some(label);
                text
            }
            Err(problem) => problem,
        };
        unsafe { SetWindowTextW(self.shown, wide(&text).as_ptr()) };
    }

    pub fn bring_to_front(&self) {
        unsafe { SetForegroundWindow(self.window) };
    }
}

impl Drop for Picker {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.window);
            THEME.with(|theme| theme.set(None));
            for font in self.fonts {
                DeleteObject(font);
            }
            for brush in self.brushes {
                DeleteObject(brush);
            }
        }
    }
}

/// The background, and the rounded card behind the shortcut.
unsafe fn paint_background(window: HWND, dc: HDC, theme: Theme) {
    unsafe {
        let mut client = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        GetClientRect(window, &mut client);
        FillRect(dc, &client, theme.background);
        let s = |v: f32| (v * theme.scale).round() as i32;
        let pen = CreatePen(PS_SOLID, s(1.0).max(1), theme.palette.border);
        let old_pen = SelectObject(dc, pen);
        let old_brush = SelectObject(dc, theme.card);
        RoundRect(
            dc,
            s(PAD),
            s(CARD_TOP),
            s(WIDTH - PAD),
            s(CARD_TOP + CARD_HEIGHT),
            s(16.0),
            s(16.0),
        );
        SelectObject(dc, old_brush);
        SelectObject(dc, old_pen);
        DeleteObject(pen);
    }
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let theme = THEME.with(Cell::get);
    match (message, theme) {
        (WM_ERASEBKGND, Some(theme)) => {
            unsafe { paint_background(window, wparam as HDC, theme) };
            return 1;
        }
        (WM_PAINT, Some(_)) => {
            // Everything is drawn in WM_ERASEBKGND; just validate.
            unsafe {
                let mut paint: PAINTSTRUCT = std::mem::zeroed();
                BeginPaint(window, &mut paint);
                EndPaint(window, &paint);
            }
            return 0;
        }
        (WM_CTLCOLORSTATIC, Some(theme)) => {
            let dc = wparam as HDC;
            let id = unsafe { GetDlgCtrlID(lparam as HWND) } as usize;
            let (color, back, brush) = match id {
                SHOWN => (theme.palette.text, theme.palette.card, theme.card),
                INSTRUCTIONS => (
                    theme.palette.muted,
                    theme.palette.background,
                    theme.background,
                ),
                _ => (
                    theme.palette.text,
                    theme.palette.background,
                    theme.background,
                ),
            };
            unsafe {
                SetTextColor(dc, color);
                SetBkColor(dc, back);
            }
            return brush as LRESULT;
        }
        // The corners around the rounded buttons.
        (WM_CTLCOLORBTN, Some(theme)) => return theme.background as LRESULT,
        _ => {}
    }
    // The app closes the window when it handles the choice.
    let choice = match message {
        WM_COMMAND => match wparam & 0xFFFF {
            SAVE => Some(Choice::Save),
            RESET => Some(Choice::Reset),
            CANCEL => Some(Choice::Cancel),
            _ => None,
        },
        WM_CLOSE => Some(Choice::Cancel),
        _ => None,
    };
    match choice {
        Some(choice) => {
            post(AppEvent::Picked(choice));
            0
        }
        None => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}
