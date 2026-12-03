//! Settings live in `%APPDATA%\Presswrite\config.toml`. The tray menu opens
//! the file in your editor and reloads it. The first run writes `TEMPLATE`.

use serde::Deserialize;
use std::path::{Path, PathBuf};

pub const DEFAULT_MODEL: &str = "parakeet-tdt-0.6b-v2-int8";
/// Silero voice detection, in the models folder.
pub const VAD_MODEL: &str = "silero_vad_v4.onnx";

pub const TEMPLATE: &str = r#"# Presswrite settings. Save this file, then choose "Reload Settings" from the tray menu.

# Hold to talk, release to insert. Double-tap to keep listening, then tap to stop.
# Examples: "Ctrl+Shift+Space", "Ctrl+Alt+Space", "F13", "CapsLock", "RightCtrl", "RightAlt".
# CapsLock and the Right* keys are dedicated to dictation while Presswrite runs.
shortcut = "Ctrl+Shift+Space"

# The speech model: a name in the "models" folder next to Presswrite.exe, or a full path.
# parakeet-tdt-0.6b-v2-int8 (a folder) is English only, accurate, and fast on any recent CPU.
# Whisper models are .bin files, such as ggml-large-v3-turbo-q8_0.bin. Without a separate
# graphics card they're much slower, but they take spelling hints from vocabulary below.
model = "parakeet-tdt-0.6b-v2-int8"

# Whisper only: use the graphics card when this build supports it. Set to false to force the CPU.
use_gpu = true

# Whisper only: 1 is fastest. 5 searches more alternatives and can fix a word or two.
beam_size = 5

# Spelling fixes, separated by commas or new lines. Write "heard -> correct" for a recurring
# mistake. With Whisper, a plain term also helps it spell that word.
vocabulary = """
Wispr Flow, Claude Code, agentic coding, pull request, deployment, rollback,
Trace Gains -> TraceGains, Trayskine's -> TraceGains
"""

# Put your previous clipboard text back after pasting.
restore_clipboard = true

# Add a space after each dictation so the next one doesn't run into it.
trailing_space = true
"#;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub shortcut: String,
    pub model: String,
    pub use_gpu: bool,
    pub beam_size: i32,
    pub vocabulary: String,
    pub restore_clipboard: bool,
    pub trailing_space: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            shortcut: "Ctrl+Shift+Space".into(),
            model: DEFAULT_MODEL.into(),
            use_gpu: true,
            beam_size: 5,
            vocabulary:
                "Wispr Flow, Claude Code, agentic coding, pull request, deployment, rollback,\n\
                         Trace Gains -> TraceGains, Trayskine's -> TraceGains\n"
                    .into(),
            restore_clipboard: true,
            trailing_space: true,
        }
    }
}

impl Config {
    pub fn parse(text: &str) -> Result<Self, String> {
        // Some editors start UTF-8 files with a byte order mark.
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        toml::from_str(text).map_err(|e| e.to_string())
    }

    /// Reads the file, creating it from the template on first run.
    pub fn load_or_create(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if let Some(folder) = path.parent() {
                    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
                }
                std::fs::write(path, TEMPLATE).map_err(|e| e.to_string())?;
                Ok(Self::default())
            }
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    pub fn model_path(&self, app_folder: &Path) -> PathBuf {
        resolve_model(&self.model, app_folder)
    }
}

pub fn resolve_model(model: &str, app_folder: &Path) -> PathBuf {
    let path = PathBuf::from(model);
    if path.is_absolute() {
        path
    } else {
        app_folder.join("models").join(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_matches_defaults() {
        assert_eq!(Config::parse(TEMPLATE).unwrap(), Config::default());
    }

    #[test]
    fn missing_fields_use_defaults_and_typos_are_errors() {
        let partial = Config::parse("beam_size = 1").unwrap();
        assert_eq!(partial.beam_size, 1);
        assert_eq!(partial.shortcut, "Ctrl+Shift+Space");
        assert!(Config::parse("shortcutt = \"F13\"").is_err());
    }

    #[test]
    fn accepts_byte_order_mark() {
        let config = Config::parse("\u{feff}beam_size = 1\n").unwrap();
        assert_eq!(config.beam_size, 1);
    }

    #[test]
    fn model_paths() {
        let folder = Path::new("app");
        assert_eq!(
            resolve_model("m.bin", folder),
            Path::new("app").join("models").join("m.bin")
        );
    }
}
