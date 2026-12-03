//! The status pill near the bottom of the screen. It never takes focus
//! (WS_EX_NOACTIVATE), ignores the mouse (WS_EX_TRANSPARENT) and stays off the
//! taskbar (WS_EX_TOOLWINDOW), so your cursor stays in the editor.

use super::audio::Level;
use super::util::wide;
use std::cell::RefCell;
use std::sync::atomic::Ordering;
use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CLEARTYPE_QUALITY, CreateFontW, CreateRoundRectRgn, CreateSolidBrush,
    DEFAULT_CHARSET, DT_CALCRECT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteObject, DrawTextW,
    EndPaint, FW_SEMIBOLD, FillRect, GetDC, GetMonitorInfoW, HDC, HFONT, InvalidateRect,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, PAINTSTRUCT, ReleaseDC, SelectObject,
    SetBkMode, SetTextColor, SetWindowRgn, TRANSPARENT,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetForegroundWindow, HWND_TOPMOST, KillTimer, LWA_ALPHA,
    RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SetLayeredWindowAttributes,
    SetTimer, SetWindowPos, ShowWindow, WM_PAINT, WM_TIMER, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const TIMER_METER: usize = 1;
const TIMER_HIDE: usize = 2;
const BARS: usize = 9;
const BACKGROUND: u32 = rgb(24, 27, 33);
const TEXT: u32 = rgb(230, 242, 255);
const ACCENT: u32 = rgb(59, 200, 245);

const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}

#[derive(Default)]
struct State {
    text: Vec<u16>,
    meter: Option<Level>,
    history: [f32; BARS],
    font: usize,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

pub struct Overlay {
    window: HWND,
}

impl Overlay {
    pub fn create(instance: HINSTANCE) -> Self {
        let class = wide("PresswriteOverlay");
        unsafe {
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(procedure);
            wc.hInstance = instance;
            wc.lpszClassName = class.as_ptr();
            RegisterClassW(&wc);
            let window = CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_TRANSPARENT,
                class.as_ptr(),
                wide("Presswrite").as_ptr(),
                WS_POPUP,
                0,
                0,
                10,
                10,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            );
            SetLayeredWindowAttributes(window, 0, 238, LWA_ALPHA);
            Self { window }
        }
    }

    /// Shows a message. With a meter, the bars follow the microphone level.
    pub fn show(&self, text: &str, meter: Option<Level>) {
        let scale = unsafe { GetDpiForWindow(self.window) }.max(96) as f32 / 96.0;
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            state.text = text.encode_utf16().collect();
            state.meter = meter.clone();
            state.history = [0.0; BARS];
            if state.font == 0 {
                let face = wide("Segoe UI");
                state.font = unsafe {
                    CreateFontW(
                        -(15.0 * scale) as i32,
                        0,
                        0,
                        0,
                        FW_SEMIBOLD as i32,
                        0,
                        0,
                        0,
                        DEFAULT_CHARSET as u32,
                        0,
                        0,
                        CLEARTYPE_QUALITY as u32,
                        0,
                        face.as_ptr(),
                    )
                } as usize;
            }
        });
        unsafe {
            KillTimer(self.window, TIMER_HIDE);
            if meter.is_some() {
                SetTimer(self.window, TIMER_METER, 33, None);
            } else {
                KillTimer(self.window, TIMER_METER);
            }
        }
        self.place(scale);
        unsafe {
            InvalidateRect(self.window, std::ptr::null(), 0);
            ShowWindow(self.window, SW_SHOWNOACTIVATE);
        }
    }

    /// Shows a message, then hides after `milliseconds`.
    pub fn flash(&self, text: &str, milliseconds: u32) {
        self.show(text, None);
        unsafe { SetTimer(self.window, TIMER_HIDE, milliseconds, None) };
    }

    pub fn hide(&self) {
        unsafe {
            KillTimer(self.window, TIMER_METER);
            KillTimer(self.window, TIMER_HIDE);
            ShowWindow(self.window, SW_HIDE);
        }
        STATE.with(|state| state.borrow_mut().meter = None);
    }

    /// Bottom centre of the screen you're working on, sized to the text.
    fn place(&self, scale: f32) {
        let s = |v: f32| (v * scale).round() as i32;
        let text_width = STATE.with(|state| {
            let state = state.borrow();
            unsafe {
                let dc = GetDC(self.window);
                let old = SelectObject(dc, state.font as HFONT);
                let mut rect = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                draw_text(
                    dc,
                    &state.text,
                    &mut rect,
                    DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
                );
                SelectObject(dc, old);
                ReleaseDC(self.window, dc);
                rect.right - rect.left
            }
        });
        let (width, height) = (s(16.0 + 52.0 + 12.0 + 18.0) + text_width, s(44.0));
        unsafe {
            let monitor = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTONEAREST);
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(monitor, &mut info);
            let area = info.rcWork;
            let x = area.left + (area.right - area.left - width) / 2;
            let y = area.bottom - height - s(40.0);
            SetWindowPos(
                self.window,
                HWND_TOPMOST,
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE,
            );
            let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, height, height);
            SetWindowRgn(self.window, region, 1); // The window owns the region now.
        }
    }
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_TIMER if wparam == TIMER_HIDE => {
            unsafe {
                KillTimer(window, TIMER_HIDE);
                ShowWindow(window, SW_HIDE);
            }
            0
        }
        WM_TIMER if wparam == TIMER_METER => {
            STATE.with(|state| {
                let mut state = state.borrow_mut();
                if let Some(level) = &state.meter {
                    let rms = f32::from_bits(level.load(Ordering::Relaxed));
                    // Roughly: quiet room 0.1, normal speech 0.5 to 1.
                    let value = (rms.sqrt() * 3.2).min(1.0);
                    state.history.rotate_left(1);
                    state.history[BARS - 1] = value;
                }
            });
            unsafe { InvalidateRect(window, std::ptr::null(), 0) };
            0
        }
        WM_PAINT => {
            unsafe { paint(window) };
            0
        }
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

unsafe fn paint(window: HWND) {
    unsafe {
        let mut paint: PAINTSTRUCT = std::mem::zeroed();
        let dc = BeginPaint(window, &mut paint);
        let scale = GetDpiForWindow(window).max(96) as f32 / 96.0;
        let s = |v: f32| (v * scale).round() as i32;
        let mut client = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect(window, &mut client);

        let background = CreateSolidBrush(BACKGROUND);
        FillRect(dc, &client, background);
        DeleteObject(background);

        STATE.with(|state| {
            let state = state.borrow();
            let accent = CreateSolidBrush(ACCENT);
            let middle = client.bottom / 2;
            let (left, bar, gap) = (s(18.0), s(3.0).max(2), s(2.5).max(1));
            for (index, value) in state.history.iter().enumerate() {
                // Without a meter, show a calm static mark.
                let value = if state.meter.is_some() {
                    value.max(0.08)
                } else {
                    [0.3, 0.55, 0.8, 1.0, 0.8, 0.55, 0.3, 0.2, 0.15][index] * 0.7
                };
                let half = ((s(13.0) as f32) * value).max(1.0) as i32;
                let x = left + index as i32 * (bar + gap);
                let rect = RECT {
                    left: x,
                    top: middle - half,
                    right: x + bar,
                    bottom: middle + half,
                };
                FillRect(dc, &rect, accent);
            }
            DeleteObject(accent);

            let old = SelectObject(dc, state.font as HFONT);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, TEXT);
            let mut rect = RECT {
                left: s(16.0 + 52.0 + 12.0),
                top: 0,
                right: client.right - s(12.0),
                bottom: client.bottom,
            };
            draw_text(
                dc,
                &state.text,
                &mut rect,
                DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
            );
            SelectObject(dc, old);
        });
        EndPaint(window, &paint);
    }
}

/// Windows can paint the overlay before it has any text. DrawTextW reads the
/// text even when the length is 0, and an empty Vec's pointer is only a
/// placeholder, so that crashed the app at startup.
unsafe fn draw_text(dc: HDC, text: &[u16], rect: &mut RECT, format: u32) {
    if text.is_empty() {
        return;
    }
    let mut text = text.to_vec(); // DrawTextW takes a mutable buffer.
    unsafe { DrawTextW(dc, text.as_mut_ptr(), text.len() as i32, rect, format) };
}
