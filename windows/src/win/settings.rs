//! The settings panel: a Windows 11 style flyout that opens when you click
//! the tray icon. Switches and choices are saved to the settings file at
//! once, keeping your comments, and apply without a restart. The right-click
//! menu is still there, as a plain menu.
//!
//! The panel is drawn in code: shapes antialiased into a bitmap, then text
//! with GDI on top. It follows the Windows light or dark app setting. Arrow
//! keys or Tab move between controls, Enter or Space uses one, and Escape or
//! clicking elsewhere closes it.

use super::picker::dark_mode;
use super::util::wide;
use super::{AppEvent, post};
use std::cell::RefCell;
use std::sync::Once;
use windows_sys::Win32::Foundation::{
    HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, CLEARTYPE_QUALITY,
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DEFAULT_CHARSET, DIB_RGB_COLORS,
    DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER,
    DeleteDC, DeleteObject, DrawTextW, EndPaint, FW_NORMAL, FW_SEMIBOLD, GetMonitorInfoW,
    GetTextExtentPoint32W, HDC, HFONT, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromPoint, PAINTSTRUCT, SRCCOPY, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_DOWN, VK_ESCAPE, VK_LEFT,
    VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetCursorPos, HWND_TOPMOST,
    IDC_ARROW, LoadCursorW, RegisterClassW, SW_SHOW, SWP_NOACTIVATE, SetForegroundWindow,
    SetWindowPos, ShowWindow, WA_INACTIVE, WM_ACTIVATE, WM_ERASEBKGND, WM_KEYDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WNDCLASSW, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

// Not in windows-sys's WindowsAndMessaging; TrackMouseEvent sends it.
const WM_MOUSELEAVE: u32 = 0x02A3;

/// Something the panel asks the app to do, beyond saving a setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    KeyboardShortcut,
    MouseShortcut,
    Microphone,
    SettingsFile,
    Learned,
    Teach,
    Log,
}

/// What you did in the panel, sent to the app with `AppEvent::Panel`.
pub enum Pick {
    /// Save a setting under its name in the settings file.
    Set(&'static str, toml::Value),
    Do(Action),
    /// The panel lost focus or Escape was pressed; which window it was.
    Closed(usize),
}

pub enum Row {
    Header {
        title: String,
        status: String,
    },
    Section(&'static str),
    Switch {
        key: &'static str,
        label: &'static str,
        on: bool,
    },
    /// A setting with a few values, shown as buttons side by side.
    Choice {
        key: &'static str,
        label: &'static str,
        /// Each value as it's written in the settings file, and its label.
        options: &'static [(&'static str, &'static str)],
        current: String,
    },
    /// A row that opens something, showing the current value.
    Link {
        action: Action,
        label: &'static str,
        value: String,
    },
    /// Text buttons in a line at the bottom.
    Links(&'static [(Action, &'static str)]),
}

// Layout, in pixels at 100% scaling.
const WIDTH: f32 = 360.0;
const MARGIN: f32 = 12.0;
const INSET: f32 = 14.0;

fn height(row: &Row) -> f32 {
    match row {
        Row::Header { .. } => 56.0,
        Row::Section(_) => 28.0,
        Row::Links(_) => 40.0,
        _ => 36.0,
    }
}

fn card_row(row: &Row) -> bool {
    matches!(row, Row::Switch { .. } | Row::Choice { .. } | Row::Link { .. })
}

const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) << 16 | (g as u32) << 8 | b as u32
}

/// Windows 11's flyout colors, as 0xRRGGBB.
struct Palette {
    background: u32,
    card: u32,
    border: u32,
    hover: u32,
    text: u32,
    muted: u32,
    accent: u32,
    on_accent: u32,
    off: u32,
}

fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            background: rgb(32, 32, 32),
            card: rgb(43, 43, 43),
            border: rgb(58, 58, 58),
            hover: rgb(55, 55, 55),
            text: rgb(255, 255, 255),
            muted: rgb(170, 170, 170),
            accent: rgb(96, 205, 255),
            on_accent: rgb(0, 0, 0),
            off: rgb(160, 160, 160),
        }
    } else {
        Palette {
            background: rgb(243, 243, 243),
            card: rgb(251, 251, 251),
            border: rgb(229, 229, 229),
            hover: rgb(236, 236, 236),
            text: rgb(26, 26, 26),
            muted: rgb(96, 96, 96),
            accent: rgb(0, 95, 184),
            on_accent: rgb(255, 255, 255),
            off: rgb(117, 117, 117),
        }
    }
}

#[derive(Clone)]
enum Hit {
    Set(&'static str, toml::Value),
    Do(Action),
}

struct State {
    rows: Vec<Row>,
    /// What can be clicked or focused, in order, from the last paint.
    stops: Vec<(RECT, Hit)>,
    /// The control under the pointer, or reached with the keyboard.
    active: Option<usize>,
    tracking: bool,
    dark: bool,
    scale: f32,
    /// Title, body, small and section heading.
    fonts: [HFONT; 4],
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

pub struct Panel {
    pub window: HWND,
}

impl Panel {
    pub fn open(instance: HINSTANCE, rows: Vec<Row>) -> Self {
        static REGISTER: Once = Once::new();
        let class = wide("PresswriteSettings");
        REGISTER.call_once(|| unsafe {
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(procedure);
            wc.hInstance = instance;
            wc.hCursor = LoadCursorW(std::ptr::null_mut(), IDC_ARROW);
            wc.lpszClassName = class.as_ptr();
            RegisterClassW(&wc);
        });
        let dark = dark_mode();
        unsafe {
            let window = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                class.as_ptr(),
                wide("Presswrite settings").as_ptr(),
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
            // Rounded corners and a shadow on Windows 11, like its flyouts.
            let round = DWMWCP_ROUND;
            DwmSetWindowAttribute(
                window,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                (&round as *const i32).cast(),
                std::mem::size_of::<i32>() as u32,
            );
            if dark {
                let on: i32 = 1;
                DwmSetWindowAttribute(
                    window,
                    DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                    (&on as *const i32).cast(),
                    std::mem::size_of::<i32>() as u32,
                );
            }
            let scale = GetDpiForWindow(window).max(96) as f32 / 96.0;
            let fonts = [
                font(20.0 * scale, FW_SEMIBOLD as i32),
                font(14.0 * scale, FW_NORMAL as i32),
                font(12.0 * scale, FW_NORMAL as i32),
                font(13.0 * scale, FW_SEMIBOLD as i32),
            ];
            STATE.with_borrow_mut(|state| {
                *state = Some(State {
                    rows,
                    stops: Vec::new(),
                    active: None,
                    tracking: false,
                    dark,
                    scale,
                    fonts,
                })
            });
            let panel = Self { window };
            panel.place();
            ShowWindow(window, SW_SHOW);
            SetForegroundWindow(window);
            panel
        }
    }

    /// Shows the settings as they are now, after one changed.
    pub fn update(&self, rows: Vec<Row>) {
        let resize = STATE.with_borrow_mut(|state| {
            let state = state.as_mut()?;
            let before: f32 = state.rows.iter().map(height).sum();
            state.rows = rows;
            Some(before != state.rows.iter().map(height).sum::<f32>())
        });
        if resize == Some(true) {
            self.place();
        }
        unsafe { InvalidateRect(self.window, std::ptr::null(), 0) };
    }

    /// In the corner of the screen nearest the pointer, which is by the tray
    /// icon wherever the taskbar is.
    // ponytail: no scrolling; at 150% scaling the panel needs about 975
    // pixels of height, which fits a 1080p screen with the taskbar.
    fn place(&self) {
        let Some((scale, content)) = STATE.with_borrow(|state| {
            state
                .as_ref()
                .map(|s| (s.scale, s.rows.iter().map(height).sum::<f32>()))
        }) else {
            return;
        };
        let width = (WIDTH * scale).round() as i32;
        let height = ((content + MARGIN) * scale).round() as i32;
        let gap = (MARGIN * scale).round() as i32;
        unsafe {
            let mut point = POINT { x: 0, y: 0 };
            GetCursorPos(&mut point);
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST), &mut info);
            let area = info.rcWork;
            let x = if point.x > (area.left + area.right) / 2 {
                area.right - width - gap
            } else {
                area.left + gap
            };
            let y = if point.y > (area.top + area.bottom) / 2 {
                area.bottom - height - gap
            } else {
                area.top + gap
            };
            SetWindowPos(self.window, HWND_TOPMOST, x, y, width, height, SWP_NOACTIVATE);
        }
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.window) };
        if let Some(state) = STATE.with_borrow_mut(Option::take) {
            for font in state.fonts {
                unsafe { DeleteObject(font) };
            }
        }
    }
}

fn font(height: f32, weight: i32) -> HFONT {
    unsafe {
        CreateFontW(
            -height.round() as i32,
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
            wide("Segoe UI").as_ptr(),
        )
    }
}

/// The bitmap being drawn, 0xRRGGBB per pixel, top row first.
struct Canvas<'a> {
    pixels: &'a mut [u32],
    width: i32,
    height: i32,
}

impl Canvas<'_> {
    /// Blends in a rounded rectangle with soft edges: GDI's RoundRect is
    /// jagged, which looks dated next to Windows 11's own controls.
    fn fill(&mut self, (x, y, w, h): (f32, f32, f32, f32), radius: f32, color: u32) {
        let r = radius.min(w / 2.0).min(h / 2.0);
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        let rows = (y.floor().max(0.0) as i32)..((y + h).ceil() as i32).min(self.height);
        for py in rows {
            for px in (x.floor().max(0.0) as i32)..((x + w).ceil() as i32).min(self.width) {
                let dx = ((px as f32 + 0.5 - cx).abs() - (w / 2.0 - r)).max(0.0);
                let dy = ((py as f32 + 0.5 - cy).abs() - (h / 2.0 - r)).max(0.0);
                let outside = (dx * dx + dy * dy).sqrt() - r;
                let alpha = (0.5 - outside).clamp(0.0, 1.0);
                if alpha > 0.0 {
                    let pixel = &mut self.pixels[(py * self.width + px) as usize];
                    *pixel = mix(*pixel, color, alpha);
                }
            }
        }
    }

    /// A rounded rectangle with a one-pixel border.
    fn framed(&mut self, (x, y, w, h): (f32, f32, f32, f32), radius: f32, border: u32, fill: u32, line: f32) {
        self.fill((x, y, w, h), radius, border);
        self.fill((x + line, y + line, w - 2.0 * line, h - 2.0 * line), radius - line, fill);
    }
}

fn mix(under: u32, over: u32, alpha: f32) -> u32 {
    let channel = |shift: u32| {
        let a = (under >> shift & 0xFF) as f32;
        let b = (over >> shift & 0xFF) as f32;
        ((a + (b - a) * alpha).round() as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

/// GDI wants 0xBBGGRR.
fn colorref(color: u32) -> u32 {
    (color & 0xFF) << 16 | (color & 0xFF00) | (color >> 16 & 0xFF)
}

fn rect((x, y, w, h): (f32, f32, f32, f32)) -> RECT {
    RECT {
        left: x.round() as i32,
        top: y.round() as i32,
        right: (x + w).round() as i32,
        bottom: (y + h).round() as i32,
    }
}

struct Text {
    text: String,
    at: RECT,
    font: usize,
    color: u32,
    format: u32,
}

/// How wide `text` is in `font`.
unsafe fn measure(dc: HDC, font: HFONT, text: &str) -> f32 {
    let text: Vec<u16> = text.encode_utf16().collect();
    let mut size = SIZE { cx: 0, cy: 0 };
    unsafe {
        let old = SelectObject(dc, font);
        GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32, &mut size);
        SelectObject(dc, old);
    }
    size.cx as f32
}

unsafe fn draw(target: HDC, width: i32, tall: i32, state: &mut State) {
    unsafe {
        let dc = CreateCompatibleDC(target);
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -tall, // top row first
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        if bitmap.is_null() || bits.is_null() {
            DeleteDC(dc);
            return;
        }
        let old_bitmap = SelectObject(dc, bitmap);
        let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, (width * tall) as usize);
        let colors = palette(state.dark);
        pixels.fill(colors.background);
        let mut canvas = Canvas {
            pixels,
            width,
            height: tall,
        };
        let s = state.scale;
        let line = s.round().max(1.0);
        let (left, right) = (MARGIN * s, width as f32 - MARGIN * s);
        let mut tops = Vec::with_capacity(state.rows.len());
        let mut y = 0.0;
        for row in &state.rows {
            tops.push(y);
            y += height(row) * s;
        }
        let bottom = |i: usize| tops[i] + height(&state.rows[i]) * s;

        // A card behind each run of settings, with lines between them.
        let mut i = 0;
        while i < state.rows.len() {
            if !card_row(&state.rows[i]) {
                i += 1;
                continue;
            }
            let start = i;
            while i < state.rows.len() && card_row(&state.rows[i]) {
                i += 1;
            }
            let area = (left, tops[start], right - left, bottom(i - 1) - tops[start]);
            canvas.framed(area, 8.0 * s, colors.border, colors.card, line);
            for row in start + 1..i {
                canvas.fill((left + INSET * s, tops[row], right - left - INSET * s - line, line), 0.0, colors.border);
            }
        }

        let active = state.active;
        let mut stops: Vec<(RECT, Hit)> = Vec::new();
        let mut texts: Vec<Text> = Vec::new();
        let label = |text: &str, top: f32, h: f32, end: f32| Text {
            text: text.into(),
            at: rect((left + INSET * s, top, end - left - INSET * s, h)),
            font: 1,
            color: colors.text,
            format: DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        };
        for (index, row) in state.rows.iter().enumerate() {
            let (top, h) = (tops[index], height(row) * s);
            let whole = (left, top, right - left, h);
            let inset = (left + 4.0 * s, top + 3.0 * s, right - left - 8.0 * s, h - 6.0 * s);
            match row {
                Row::Header { title, status } => {
                    texts.push(Text {
                        text: title.clone(),
                        at: rect((left + 4.0 * s, top + 8.0 * s, right - left, 26.0 * s)),
                        font: 0,
                        color: colors.text,
                        format: DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                    });
                    texts.push(Text {
                        text: status.clone(),
                        at: rect((left + 4.0 * s, top + 34.0 * s, right - left - 4.0 * s, 18.0 * s)),
                        font: 2,
                        color: colors.muted,
                        format: DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    });
                }
                Row::Section(title) => texts.push(Text {
                    text: title.to_string(),
                    at: rect((left + 4.0 * s, top + 8.0 * s, right - left, h - 8.0 * s)),
                    font: 3,
                    color: colors.text,
                    format: DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                }),
                Row::Switch { key, label: text, on } => {
                    if active == Some(stops.len()) {
                        canvas.fill(inset, 5.0 * s, colors.hover);
                    }
                    stops.push((rect(whole), Hit::Set(*key, toml::Value::Boolean(!on))));
                    let (w, th) = (40.0 * s, 20.0 * s);
                    let track = (right - INSET * s - w, top + (h - th) / 2.0, w, th);
                    let knob = 12.0 * s;
                    let knob_y = track.1 + (th - knob) / 2.0;
                    if *on {
                        canvas.fill(track, th / 2.0, colors.accent);
                        let x = track.0 + w - 4.0 * s - knob;
                        canvas.fill((x, knob_y, knob, knob), knob / 2.0, colors.on_accent);
                    } else {
                        let track_fill = if active == Some(stops.len() - 1) { colors.hover } else { colors.card };
                        canvas.framed(track, th / 2.0, colors.off, track_fill, line);
                        canvas.fill((track.0 + 4.0 * s, knob_y, knob, knob), knob / 2.0, colors.off);
                    }
                    texts.push(label(text, top, h, track.0 - 8.0 * s));
                }
                Row::Choice { key, label: text, options, current } => {
                    let pad = 12.0 * s;
                    let widths: Vec<f32> = options
                        .iter()
                        .map(|(_, name)| measure(dc, state.fonts[2], name) + 2.0 * pad)
                        .collect();
                    let gap = 2.0 * s;
                    let total = widths.iter().sum::<f32>() + gap * (options.len() + 1) as f32;
                    let ph = 26.0 * s;
                    let py = top + (h - ph) / 2.0;
                    let mut x = right - INSET * s + gap - total;
                    canvas.fill((x - gap, py - gap, total, ph + 2.0 * gap), 6.0 * s, colors.hover);
                    for ((value, name), w) in options.iter().zip(&widths) {
                        let option = (x, py, *w, ph);
                        let selected = *value == current.as_str();
                        if selected {
                            canvas.fill(option, 5.0 * s, colors.accent);
                        } else {
                            if active == Some(stops.len()) {
                                canvas.fill(option, 5.0 * s, colors.border);
                            }
                            stops.push((
                                rect(option),
                                Hit::Set(*key, toml::Value::String(value.to_string())),
                            ));
                        }
                        texts.push(Text {
                            text: name.to_string(),
                            at: rect(option),
                            font: 2,
                            color: if selected { colors.on_accent } else { colors.text },
                            format: DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                        });
                        x += w + gap;
                    }
                    texts.push(label(text, top, h, right - INSET * s - total - 8.0 * s));
                }
                Row::Link { action, label: text, value } => {
                    if active == Some(stops.len()) {
                        canvas.fill(inset, 5.0 * s, colors.hover);
                    }
                    stops.push((rect(whole), Hit::Do(*action)));
                    let chevron = right - INSET * s - 10.0 * s;
                    texts.push(Text {
                        text: "›".into(),
                        at: rect((chevron, top, 10.0 * s, h)),
                        font: 1,
                        color: colors.muted,
                        format: DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
                    });
                    let middle = left + (right - left) * 0.42;
                    texts.push(Text {
                        text: value.clone(),
                        at: rect((middle, top, chevron - 8.0 * s - middle, h)),
                        font: 2,
                        color: colors.muted,
                        format: DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                    });
                    texts.push(label(text, top, h, middle));
                }
                Row::Links(links) => {
                    let w = (right - left) / links.len() as f32;
                    for (n, (action, text)) in links.iter().enumerate() {
                        let at = (left + w * n as f32, top + 6.0 * s, w, h - 8.0 * s);
                        if active == Some(stops.len()) {
                            canvas.fill(at, 5.0 * s, colors.hover);
                        }
                        stops.push((rect(at), Hit::Do(*action)));
                        texts.push(Text {
                            text: text.to_string(),
                            at: rect(at),
                            font: 2,
                            color: colors.accent,
                            format: DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                        });
                    }
                }
            }
        }

        SetBkMode(dc, TRANSPARENT as i32);
        for mut text in texts {
            let mut buffer: Vec<u16> = text.text.encode_utf16().collect();
            if buffer.is_empty() {
                continue;
            }
            let old = SelectObject(dc, state.fonts[text.font]);
            SetTextColor(dc, colorref(text.color));
            DrawTextW(
                dc,
                buffer.as_mut_ptr(),
                buffer.len() as i32,
                &mut text.at,
                text.format | DT_NOPREFIX,
            );
            SelectObject(dc, old);
        }
        BitBlt(target, 0, 0, width, tall, dc, 0, 0, SRCCOPY);
        SelectObject(dc, old_bitmap);
        DeleteObject(bitmap);
        DeleteDC(dc);
        state.stops = stops;
    }
}

fn inside(rect: &RECT, x: i32, y: i32) -> bool {
    x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom
}

/// The control at a point in the window.
fn stop_at(lparam: LPARAM) -> Option<usize> {
    let x = (lparam & 0xFFFF) as i16 as i32;
    let y = (lparam >> 16 & 0xFFFF) as i16 as i32;
    STATE.with_borrow(|state| {
        state
            .as_ref()?
            .stops
            .iter()
            .position(|(rect, _)| inside(rect, x, y))
    })
}

fn set_active(window: HWND, active: Option<usize>) {
    let changed = STATE.with_borrow_mut(|state| match state {
        Some(state) if state.active != active => {
            state.active = active;
            true
        }
        _ => false,
    });
    if changed {
        unsafe { InvalidateRect(window, std::ptr::null(), 0) };
    }
}

fn use_stop(index: Option<usize>) {
    let hit = STATE.with_borrow(|state| {
        state
            .as_ref()
            .and_then(|state| state.stops.get(index?))
            .map(|(_, hit)| hit.clone())
    });
    match hit {
        Some(Hit::Set(key, value)) => post(AppEvent::Panel(Pick::Set(key, value))),
        Some(Hit::Do(action)) => post(AppEvent::Panel(Pick::Do(action))),
        None => {}
    }
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_ERASEBKGND => return 1,
        WM_PAINT => unsafe {
            let mut paint: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(window, &mut paint);
            let mut client = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            GetClientRect(window, &mut client);
            STATE.with_borrow_mut(|state| {
                if let Some(state) = state.as_mut()
                    && client.right > 0
                    && client.bottom > 0
                {
                    draw(dc, client.right, client.bottom, state);
                }
            });
            EndPaint(window, &paint);
            return 0;
        },
        WM_MOUSEMOVE => {
            let start = STATE.with_borrow_mut(|state| {
                state
                    .as_mut()
                    .is_some_and(|state| !std::mem::replace(&mut state.tracking, true))
            });
            if start {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: window,
                    dwHoverTime: 0,
                };
                unsafe { TrackMouseEvent(&mut track) };
            }
            set_active(window, stop_at(lparam));
            return 0;
        }
        WM_MOUSELEAVE => {
            STATE.with_borrow_mut(|state| {
                if let Some(state) = state.as_mut() {
                    state.tracking = false;
                }
            });
            set_active(window, None);
            return 0;
        }
        WM_LBUTTONUP => {
            use_stop(stop_at(lparam));
            return 0;
        }
        WM_KEYDOWN => {
            let key = wparam as u16;
            let back = key == VK_UP
                || key == VK_LEFT
                || (key == VK_TAB && unsafe { GetKeyState(VK_SHIFT as i32) } < 0);
            if key == VK_ESCAPE {
                post(AppEvent::Panel(Pick::Closed(window as usize)));
            } else if key == VK_RETURN || key == VK_SPACE {
                use_stop(STATE.with_borrow(|state| state.as_ref()?.active));
            } else if back || key == VK_DOWN || key == VK_RIGHT || key == VK_TAB {
                let next = STATE.with_borrow(|state| {
                    let state = state.as_ref()?;
                    let count = state.stops.len();
                    if count == 0 {
                        return None;
                    }
                    Some(match (state.active, back) {
                        (None, false) => 0,
                        (None, true) => count - 1,
                        (Some(i), false) => (i + 1) % count,
                        (Some(i), true) => (i + count - 1) % count,
                    })
                });
                set_active(window, next);
            }
            return 0;
        }
        WM_ACTIVATE if (wparam & 0xFFFF) as u32 == WA_INACTIVE => {
            post(AppEvent::Panel(Pick::Closed(window as usize)));
        }
        _ => {}
    }
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}
