use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;
use windows_sys::Win32::Foundation::{HWND, SYSTEMTIME};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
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

/// %APPDATA%\Presswrite, for settings and the log.
pub fn data_folder() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(app_folder);
    base.join("Presswrite")
}

pub fn config_path() -> PathBuf {
    data_folder().join("config.toml")
}

pub fn log_path() -> PathBuf {
    data_folder().join("presswrite.log")
}

/// Adds a timestamped line to presswrite.log. The log records what happened
/// and how long it took, never what you said.
pub fn log(line: &str) {
    static FILE: Mutex<Option<File>> = Mutex::new(None);
    let Ok(mut file) = FILE.lock() else {
        return;
    };
    if file.is_none() {
        let path = log_path();
        let _ = std::fs::create_dir_all(data_folder());
        // Keep one older log so this never grows without limit.
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > 1_000_000) {
            let _ = std::fs::rename(&path, path.with_extension("old.log"));
        }
        *file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .ok();
    }
    if let Some(file) = file.as_mut() {
        let mut t: SYSTEMTIME = unsafe { std::mem::zeroed() };
        unsafe { GetLocalTime(&mut t) };
        let _ = writeln!(
            file,
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}  {line}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
        );
    }
}

pub fn warn(text: &str) {
    log(&format!("Warning: {}", text.replace('\n', " ")));
    message(text, MB_ICONWARNING);
}

pub fn inform(text: &str) {
    log(&text.replace('\n', " "));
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
