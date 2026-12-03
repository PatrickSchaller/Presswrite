//! The notification-area icon and its menu. The icon is drawn in code:
//! five rounded bars, coloured by state.

use super::util::wide;
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject, GetDC, ReleaseDC,
};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    GetSystemMetrics, HICON, HMENU, ICONINFO, MF_CHECKED, MF_DISABLED, MF_GRAYED, MF_POPUP,
    MF_SEPARATOR, MF_STRING, PostMessageW, SM_CXSMICON, SetForegroundWindow, TPM_BOTTOMALIGN,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_NULL,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Idle,
    Listening,
    Working,
    Problem,
}

pub struct Tray {
    window: HWND,
    callback: u32,
    icons: [HICON; 4],
    look: Look,
    tip: String,
}

impl Tray {
    pub fn add(window: HWND, callback: u32) -> Self {
        let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
        let icons = [
            draw_icon(size, [59, 200, 245]),
            draw_icon(size, [255, 82, 82]),
            draw_icon(size, [255, 184, 64]),
            draw_icon(size, [150, 150, 150]),
        ];
        let tray = Self {
            window,
            callback,
            icons,
            look: Look::Idle,
            tip: "Presswrite".into(),
        };
        tray.notify(NIM_ADD);
        tray
    }

    /// Explorer restarted: the icon must be added again.
    pub fn restore(&self) {
        self.notify(NIM_ADD);
    }

    pub fn set(&mut self, look: Look, tip: &str) {
        if self.look != look || self.tip != tip {
            self.look = look;
            self.tip = tip.to_string();
            self.notify(NIM_MODIFY);
        }
    }

    fn notify(&self, action: u32) {
        unsafe {
            let mut data: NOTIFYICONDATAW = std::mem::zeroed();
            data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            data.hWnd = self.window;
            data.uID = 1;
            data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            data.uCallbackMessage = self.callback;
            data.hIcon = self.icons[self.look as usize];
            let tip: Vec<u16> = self.tip.encode_utf16().take(data.szTip.len() - 1).collect();
            data.szTip[..tip.len()].copy_from_slice(&tip);
            Shell_NotifyIconW(action, &data);
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.notify(NIM_DELETE);
        for icon in self.icons {
            unsafe { DestroyIcon(icon) };
        }
    }
}

pub enum Item {
    Label(String),
    /// A command id, its text, and whether it's enabled.
    Command(usize, String, bool),
    /// A command id, its text, and whether it has a check mark.
    Check(usize, String, bool),
    Submenu(String, Vec<Item>),
    Separator,
}

/// Builds a menu. Destroying it also destroys its submenus.
fn build(items: &[Item]) -> HMENU {
    unsafe {
        let menu = CreatePopupMenu();
        for item in items {
            match item {
                Item::Label(text) => {
                    AppendMenuW(
                        menu,
                        MF_STRING | MF_DISABLED | MF_GRAYED,
                        0,
                        wide(text).as_ptr(),
                    );
                }
                Item::Command(id, text, enabled) => {
                    let flags = if *enabled {
                        MF_STRING
                    } else {
                        MF_STRING | MF_GRAYED
                    };
                    AppendMenuW(menu, flags, *id, wide(text).as_ptr());
                }
                Item::Check(id, text, checked) => {
                    let flags = if *checked {
                        MF_STRING | MF_CHECKED
                    } else {
                        MF_STRING
                    };
                    AppendMenuW(menu, flags, *id, wide(text).as_ptr());
                }
                Item::Submenu(text, items) => {
                    AppendMenuW(menu, MF_POPUP, build(items) as usize, wide(text).as_ptr());
                }
                Item::Separator => {
                    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
                }
            }
        }
        menu
    }
}

/// Shows the menu at the pointer and returns the chosen command, if any.
pub fn show_menu(window: HWND, items: &[Item]) -> Option<usize> {
    unsafe {
        let menu = build(items);
        let mut point = POINT { x: 0, y: 0 };
        GetCursorPos(&mut point);
        // Required so the menu closes when you click elsewhere.
        SetForegroundWindow(window);
        let chosen = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
            point.x,
            point.y,
            0,
            window,
            std::ptr::null(),
        );
        PostMessageW(window, WM_NULL, 0, 0);
        DestroyMenu(menu);
        (chosen > 0).then_some(chosen as usize)
    }
}

/// Five rounded bars with soft edges, as 32-bit colour with alpha.
fn draw_icon(size: i32, [r, g, b]: [u8; 3]) -> HICON {
    unsafe {
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size, // top-down rows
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
        let screen = GetDC(std::ptr::null_mut());
        let color = CreateDIBSection(
            screen,
            &info,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        ReleaseDC(std::ptr::null_mut(), screen);
        let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, (size * size) as usize);

        let n = size as f32;
        let heights = [0.38, 0.68, 0.92, 0.62, 0.34];
        let pitch = n / 5.0;
        let radius = pitch * 0.32;
        for y in 0..size {
            for x in 0..size {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let mut coverage: f32 = 0.0;
                for (index, height) in heights.iter().enumerate() {
                    let cx = pitch * (index as f32 + 0.5);
                    let half = (n * height / 2.0 - radius).max(0.0);
                    let dy = ((py - n / 2.0).abs() - half).max(0.0);
                    let distance = ((px - cx).powi(2) + dy * dy).sqrt();
                    coverage = coverage.max((radius + 0.5 - distance).clamp(0.0, 1.0));
                }
                let alpha = (coverage * 255.0) as u32;
                // BGRA with straight (not premultiplied) alpha, as in .ico files.
                pixels[(y * size + x) as usize] =
                    alpha << 24 | (r as u32) << 16 | (g as u32) << 8 | b as u32;
            }
        }
        let mask_bits = vec![0u8; ((size + 15) / 16 * 2 * size) as usize];
        let mask = CreateBitmap(size, size, 1, 1, mask_bits.as_ptr() as *const _);
        let icon_info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let icon = CreateIconIndirect(&icon_info);
        DeleteObject(mask);
        DeleteObject(color);
        icon
    }
}
