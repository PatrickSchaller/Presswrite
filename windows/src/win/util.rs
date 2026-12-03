use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Instant;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MessageBoxW, SW_SHOWNORMAL,
};

/// UTF-16 with a terminating zero, for Win32 string parameters.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Seconds since the app started, from a monotonic clock.
pub fn now() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}

pub fn app_folder() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_default()
}

pub fn config_path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(app_folder);
    base.join("Presswrite").join("config.toml")
}

pub fn warn(text: &str) {
    message(text, MB_ICONWARNING);
}

pub fn inform(text: &str) {
    message(text, MB_ICONINFORMATION);
}

fn message(text: &str, icon: u32) {
    let (text, title) = (wide(text), wide("Presswrite"));
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | icon | MB_SETFOREGROUND,
        )
    };
}

/// Opens a file or folder. `program` picks the app, for example notepad.exe.
pub fn open(program: Option<&str>, target: &std::path::Path) {
    let verb = wide("open");
    let target = wide(&target.display().to_string());
    unsafe {
        match program {
            Some(program) => {
                let program = wide(program);
                ShellExecuteW(
                    std::ptr::null_mut() as HWND,
                    verb.as_ptr(),
                    program.as_ptr(),
                    target.as_ptr(),
                    std::ptr::null(),
                    SW_SHOWNORMAL,
                )
            }
            None => ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                target.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            ),
        };
    }
}
