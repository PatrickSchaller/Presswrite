//! The status pill near the bottom of the screen. It never takes focus
//! (WS_EX_NOACTIVATE), ignores the mouse (WS_EX_TRANSPARENT) and stays off the
//! taskbar (WS_EX_TOOLWINDOW), so your cursor stays in the editor.
//!
//! While you talk, the live preview shows your latest words: by default as
//! two large caption lines under the meter, or (overlay = "classic") by
//! growing the pill upward into a panel.

use super::audio::Level;
use super::util::wide;
use std::cell::RefCell;
use std::sync::atomic::Ordering;
use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CLEARTYPE_QUALITY, CreateFontW, CreateRoundRectRgn, CreateSolidBrush,
    DEFAULT_CHARSET, DT_CALCRECT, DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE,
    DT_VCENTER, DT_WORDBREAK, DeleteObject, DrawTextW, EndPaint, FW_NORMAL, FW_SEMIBOLD, FillRect,
    FrameRgn, GetDC, GetMonitorInfoW, GetTextExtentPoint32W, HDC, HFONT, InvalidateRect,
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
const PREVIEW_TEXT: u32 = rgb(200, 212, 226);
/// The preview shows about three lines of your latest words.
const PREVIEW_CHARACTERS: usize = 180;
const PREVIEW_WIDTH: f32 = 540.0;
/// The status row: meter and message. The pill is exactly this tall.
const ROW: f32 = 44.0;

/// Captions: a fixed-size panel, so it doesn't jump as you talk, with the
/// status on top and your latest words in two large lines, newest brightest.
const CAPTION_WIDTH: f32 = 680.0;
const CAPTION_STATUS: f32 = 38.0;
const CAPTION_LINE: f32 = 31.0;
const CAPTION_PADDING: f32 = 24.0;
const CAPTION_HEIGHT: f32 = CAPTION_STATUS + 2.0 * CAPTION_LINE + 16.0;
const CAPTION_CORNER: f32 = 22.0;
const CAPTION_NEWEST: u32 = rgb(250, 251, 253);
const CAPTION_OLDER: u32 = rgb(150, 162, 180);
const CAPTION_STATUS_TEXT: u32 = rgb(165, 178, 198);
const BORDER: u32 = rgb(58, 64, 78);

const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}

#[derive(Default)]
struct State {
    text: Vec<u16>,
    /// Your words so far, while you talk. Empty shows just the pill.
    preview: Vec<u16>,
    meter: Option<Level>,
    history: [f32; BARS],
    font: usize,
    preview_font: usize,
    /// Show the preview as captions rather than the classic panel.
    captions: bool,
    caption_font: usize,
    status_font: usize,
}

impl State {
    fn showing_captions(&self) -> bool {
        self.captions && !self.preview.is_empty()
    }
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
                state.font = font(15.0 * scale, FW_SEMIBOLD as i32);
                state.preview_font = font(14.5 * scale, FW_NORMAL as i32);
                state.caption_font = font(21.0 * scale, FW_NORMAL as i32);
                state.status_font = font(13.0 * scale, FW_SEMIBOLD as i32);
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

    /// Captions (the default) or the classic panel, from the settings.
    pub fn set_captions(&self, captions: bool) {
        STATE.with(|state| state.borrow_mut().captions = captions);
    }

    /// Shows your words so far above the message, or just the pill when
    /// `text` is empty. Kept until `flash` or `hide`.
    pub fn preview(&self, text: &str) {
        let tail = presswrite::text::tail(text, PREVIEW_CHARACTERS);
        let changed = STATE.with(|state| {
            let mut state = state.borrow_mut();
            let preview: Vec<u16> = tail.encode_utf16().collect();
            let changed = state.preview != preview;
            state.preview = preview;
            changed && state.font != 0
        });
        if changed {
            let scale = unsafe { GetDpiForWindow(self.window) }.max(96) as f32 / 96.0;
            self.place(scale);
            unsafe { InvalidateRect(self.window, std::ptr::null(), 0) };
        }
    }

    /// Shows a message, then hides after `milliseconds`.
    pub fn flash(&self, text: &str, milliseconds: u32) {
        STATE.with(|state| state.borrow_mut().preview.clear());
        self.show(text, None);
        unsafe { SetTimer(self.window, TIMER_HIDE, milliseconds, None) };
    }

    pub fn hide(&self) {
        unsafe {
            KillTimer(self.window, TIMER_METER);
            KillTimer(self.window, TIMER_HIDE);
            ShowWindow(self.window, SW_HIDE);
        }
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            state.meter = None;
            state.preview.clear();
        });
    }

    /// Bottom centre of the screen you're working on, sized to the text. With
    /// a preview it grows upward, so the status row stays where it was.
    fn place(&self, scale: f32) {
        let s = |v: f32| (v * scale).round() as i32;
        let area = unsafe {
            let monitor = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTONEAREST);
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(monitor, &mut info);
            info.rcWork
        };
        let (width, height, corner) = STATE.with(|state| {
            let state = state.borrow();
            if state.showing_captions() {
                let width = s(CAPTION_WIDTH).min(area.right - area.left - s(48.0));
                return (width, s(CAPTION_HEIGHT), s(CAPTION_CORNER));
            }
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
                let pill = s(16.0 + 52.0 + 12.0 + 18.0) + rect.right - rect.left;
                let result = if state.preview.is_empty() {
                    (pill, s(ROW), s(ROW))
                } else {
                    let width = pill
                        .max(s(PREVIEW_WIDTH))
                        .min(area.right - area.left - s(48.0));
                    SelectObject(dc, state.preview_font as HFONT);
                    let mut text = RECT {
                        left: 0,
                        top: 0,
                        right: width - s(36.0),
                        bottom: 0,
                    };
                    draw_text(
                        dc,
                        &state.preview,
                        &mut text,
                        DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX,
                    );
                    (width, s(16.0) + text.bottom + s(ROW), s(28.0))
                };
                SelectObject(dc, old);
                ReleaseDC(self.window, dc);
                result
            }
        });
        unsafe {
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
            let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, corner, corner);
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
            if state.showing_captions() {
                paint_captions(dc, &state, &client, scale);
                return;
            }
            // The status row is at the bottom; a preview fills the space above.
            let row_top = client.bottom - s(ROW);
            let middle = row_top + s(ROW) / 2;
            // Centred: in the pill this is no shift, in a wider preview panel
            // the meter and status sit in the middle like the pill did.
            let old = SelectObject(dc, state.font as HFONT);
            let mut measured = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            draw_text(
                dc,
                &state.text,
                &mut measured,
                DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
            );
            let pill = s(16.0 + 52.0 + 12.0 + 18.0) + measured.right - measured.left;
            let shift = ((client.right - pill) / 2).max(0);
            let (bar, gap) = (s(3.0).max(2), s(2.5).max(1));
            draw_meter(dc, &state, shift + s(18.0), middle, s(13.0), bar, gap);

            SetBkMode(dc, TRANSPARENT as i32);
            SelectObject(dc, state.preview_font as HFONT);
            if !state.preview.is_empty() {
                SetTextColor(dc, PREVIEW_TEXT);
                let mut rect = RECT {
                    left: s(18.0),
                    top: s(14.0),
                    right: client.right - s(18.0),
                    bottom: row_top,
                };
                draw_text(dc, &state.preview, &mut rect, DT_WORDBREAK | DT_NOPREFIX);
            }
            SelectObject(dc, state.font as HFONT);
            SetTextColor(dc, TEXT);
            let mut rect = RECT {
                left: shift + s(16.0 + 52.0 + 12.0),
                top: row_top,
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

/// The meter's bars, starting at `left`, centred on `middle`, at most
/// `reach` above and below it.
unsafe fn draw_meter(dc: HDC, state: &State, left: i32, middle: i32, reach: i32, bar: i32, gap: i32) {
    unsafe {
        let accent = CreateSolidBrush(ACCENT);
        for (index, value) in state.history.iter().enumerate() {
            // Without a meter, show a calm static mark.
            let value = if state.meter.is_some() {
                value.max(0.08)
            } else {
                [0.3, 0.55, 0.8, 1.0, 0.8, 0.55, 0.3, 0.2, 0.15][index] * 0.7
            };
            let half = ((reach as f32) * value).max(1.0) as i32;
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
    }
}

/// The captions panel: a thin border, the meter and message centred on top,
/// then your latest words in two large lines, the newest at the bottom.
unsafe fn paint_captions(dc: HDC, state: &State, client: &RECT, scale: f32) {
    let s = |v: f32| (v * scale).round() as i32;
    unsafe {
        let region = CreateRoundRectRgn(
            0,
            0,
            client.right + 1,
            client.bottom + 1,
            s(CAPTION_CORNER),
            s(CAPTION_CORNER),
        );
        let border = CreateSolidBrush(BORDER);
        FrameRgn(dc, region, border, 1, 1);
        DeleteObject(border);
        DeleteObject(region);
        SetBkMode(dc, TRANSPARENT as i32);

        let old = SelectObject(dc, state.status_font as HFONT);
        let (bar, gap) = (s(2.5).max(2), s(2.0).max(1));
        let meter = BARS as i32 * (bar + gap) - gap;
        let message = extent(dc, &state.text);
        let left = (client.right - (meter + s(10.0) + message)) / 2;
        let middle = s(CAPTION_STATUS) / 2 + s(3.0);
        draw_meter(dc, state, left, middle, s(7.0), bar, gap);
        SetTextColor(dc, CAPTION_STATUS_TEXT);
        let mut rect = RECT {
            left: left + meter + s(10.0),
            top: middle - s(12.0),
            right: client.right,
            bottom: middle + s(12.0),
        };
        draw_text(dc, &state.text, &mut rect, DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX);

        SelectObject(dc, state.caption_font as HFONT);
        let width = client.right - 2 * s(CAPTION_PADDING);
        let text = String::from_utf16_lossy(&state.preview);
        let lines = presswrite::text::wrap(&text, width, |line| {
            extent(dc, &line.encode_utf16().collect::<Vec<u16>>())
        });
        let shown = &lines[lines.len().saturating_sub(2)..];
        for (index, line) in shown.iter().enumerate() {
            let newest = index + 1 == shown.len();
            let slot = (2 - shown.len() + index) as f32;
            let top = s(CAPTION_STATUS + slot * CAPTION_LINE);
            SetTextColor(dc, if newest { CAPTION_NEWEST } else { CAPTION_OLDER });
            let mut rect = RECT {
                left: s(CAPTION_PADDING),
                top,
                right: client.right - s(CAPTION_PADDING),
                bottom: top + s(CAPTION_LINE),
            };
            let line: Vec<u16> = line.encode_utf16().collect();
            draw_text(
                dc,
                &line,
                &mut rect,
                DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
        }
        SelectObject(dc, old);
    }
}

/// How wide `text` is in the selected font.
unsafe fn extent(dc: HDC, text: &[u16]) -> i32 {
    if text.is_empty() {
        return 0;
    }
    let mut size = SIZE { cx: 0, cy: 0 };
    unsafe { GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32, &mut size) };
    size.cx
}

fn font(height: f32, weight: i32) -> usize {
    let face = wide("Segoe UI");
    unsafe {
        CreateFontW(
            -height as i32,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            CLEARTYPE_QUALITY as u32,
            0,
            face.as_ptr(),
        ) as usize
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
