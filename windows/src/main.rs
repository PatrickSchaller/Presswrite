#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod win;

fn main() {
    #[cfg(windows)]
    win::run();
    #[cfg(not(windows))]
    eprintln!(
        "The Presswrite app runs on Windows. Use presswrite-transcribe to test recognition on this OS."
    );
}
