//! The shortcut picker: a small window where you press the keys or click the
//! mouse button you want, like the Mac app's. The hooks record it (see
//! `hook::record`); this window only shows what was recorded and reports
//! which button you clicked with `AppEvent::Picked`.

use super::util::wide;
use super::{AppEvent, post};
use std::sync::Once;
use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CLEARTYPE_QUALITY, COLOR_BTNFACE, CreateFontW, DEFAULT_CHARSET, DeleteObject, FW_NORMAL,
    FW_SEMIBOLD, GetMonitorInfoW, HBRUSH, HFONT, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
    MonitorFromPoint,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CreateWindowExW, DefWindowProcW, DestroyWindow, HMENU,
    RegisterClassW, SW_SHOWNORMAL, SWP_NOZORDER, SendMessageW, SetForegroundWindow, SetWindowPos,
    SetWindowTextW, ShowWindow, WM_CLOSE, WM_COMMAND, WM_SETFONT, WNDCLASSW, WS_CAPTION, WS_CHILD,
    WS_EX_TOPMOST, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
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

/// Centered text for a STATIC control (windows-sys has it under SystemServices).
const SS_CENTER: u32 = 1;
const SAVE: usize = 1;
const RESET: usize = 2;
const CANCEL: usize = 3;

pub struct Picker {
    window: HWND,
    shown: HWND,
    fonts: [HFONT; 2],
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
            wc.hbrBackground = (COLOR_BTNFACE + 1) as usize as HBRUSH;
            RegisterClassW(&wc);
        });
        let (title, instructions, reset) = match kind {
            Kind::Keyboard => (
                "Keyboard Shortcut",
                "Press the key or key combination you want, then click Save.\n\
                 For RightCtrl, RightAlt or RightShift alone, press and release it.",
                "Use Default",
            ),
            Kind::Mouse => (
                "Mouse Shortcut",
                "Click the mouse button you want, such as a side button, then click Save.\n\
                 For a left or right click, hold Ctrl, Shift, Alt or Win while clicking.",
                "Turn Off",
            ),
        };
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
            let scale = GetDpiForWindow(window).max(96) as f32 / 96.0;
            let s = |v: f32| (v * scale).round() as i32;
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
            let fonts = [font(12.0, FW_NORMAL), font(20.0, FW_SEMIBOLD)];
            let child = |class: &str, text: &str, style: u32, x, y, w, h, id: usize, big: bool| {
                let control = CreateWindowExW(
                    0,
                    wide(class).as_ptr(),
                    wide(text).as_ptr(),
                    WS_CHILD | WS_VISIBLE | style,
                    s(x),
                    s(y),
                    s(w),
                    s(h),
                    window,
                    id as HMENU,
                    instance,
                    std::ptr::null(),
                );
                SendMessageW(control, WM_SETFONT, fonts[big as usize] as WPARAM, 1);
                control
            };
            child("STATIC", instructions, 0, 20.0, 16.0, 440.0, 40.0, 0, false);
            let shown = child(
                "STATIC", current, SS_CENTER, 20.0, 66.0, 440.0, 34.0, 0, true,
            );
            let button = WS_TABSTOP;
            child(
                "BUTTON",
                "Save",
                button | BS_DEFPUSHBUTTON as u32,
                140.0,
                116.0,
                100.0,
                30.0,
                SAVE,
                false,
            );
            child(
                "BUTTON",
                reset,
                button | BS_PUSHBUTTON as u32,
                250.0,
                116.0,
                100.0,
                30.0,
                RESET,
                false,
            );
            child(
                "BUTTON",
                "Cancel",
                button | BS_PUSHBUTTON as u32,
                360.0,
                116.0,
                100.0,
                30.0,
                CANCEL,
                false,
            );

            // Size the outer window for that client area, centred on the main screen.
            let mut frame = RECT {
                left: 0,
                top: 0,
                right: s(480.0),
                bottom: s(162.0),
            };
            windows_sys::Win32::UI::HiDpi::AdjustWindowRectExForDpi(
                &mut frame,
                WS_CAPTION | WS_SYSMENU,
                0,
                WS_EX_TOPMOST,
                GetDpiForWindow(window),
            );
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
            for font in self.fonts {
                DeleteObject(font);
            }
        }
    }
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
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
