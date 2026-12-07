//! Settings live in `%APPDATA%\Presswrite\config.toml`. The tray menu opens
//! the file in your editor and reloads it. The first run writes `TEMPLATE`.

use serde::Deserialize;
use std::path::{Path, PathBuf};

pub const DEFAULT_MODEL: &str = "parakeet-tdt-0.6b-v2-int8";
/// Silero voice detection, in the models folder.
pub const VAD_MODEL: &str = "silero_vad_v4.onnx";
/// OpenWhispr Cleanup 0.8B, the natural cleanup model, in the models folder.
pub const CLEANUP_MODEL: &str = "openwhispr-cleanup-0.8b-v1-Q8_0.gguf";

/// The natural cleanup helper, beside its llama.cpp DLLs, and its model.
pub fn cleanup_files(app_folder: &Path) -> (PathBuf, PathBuf) {
    (
        app_folder.join("cleanup").join("presswrite-cleanup.exe"),
        app_folder.join("models").join(CLEANUP_MODEL),
    )
}

pub const TEMPLATE: &str = r#"# Presswrite settings. Save this file, then choose "Reload Settings" from the tray menu.

# Hold to talk, release to insert. Double-tap to keep listening, then tap to stop.
# Examples: "Ctrl+Shift+Space", "Ctrl+Alt+Space", "F13", "CapsLock", or a modifier on its own:
# "LeftCtrl", "RightCtrl", "RightAlt", "LeftShift", "LeftWin"... A modifier on its own still works
# in other shortcuts: pressing another key while holding it (Ctrl+C) doesn't start dictation.
# CapsLock and F-keys are dedicated to dictation while Presswrite runs.
# Easiest to set from the tray menu: Keyboard Shortcut...
shortcut = "Ctrl+Shift+Space"

# Optional mouse button that works the same way, alongside the keyboard shortcut.
# "Mouse4" and "Mouse5" are the side buttons (usually Back and Forward), "MiddleClick" the wheel.
# Left and right clicks need a modifier, like "Ctrl+LeftClick". Empty turns it off.
# Extra buttons that your mouse software turns into a key work too, like "BrowserBack" or "F13".
# Easiest to set from the tray menu: Mouse Shortcut...
mouse_shortcut = ""

# The microphone, by name. Empty uses the Windows default input device.
# Easiest to choose from the tray menu: Microphone.
microphone = ""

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

# Show your words in the overlay while you talk, about a second behind you.
live_preview = true

# How the overlay shows them: "captions" for two large lines that scroll like subtitles, or
# "classic" for the smaller panel that grows with your words.
overlay = "captions"

# How the text goes in: "paste" puts it on the clipboard and presses Ctrl+V, which works
# everywhere. "type" types it out instead and never touches your clipboard. Remote desktops,
# terminals and long dictations are still pasted, because typing into them can drop letters.
insert = "paste"

# Put what was on your clipboard back after pasting: text, images, files.
restore_clipboard = true

# Fit each dictation to the text around your cursor: a space before it when it would run into
# the previous word, a lowercase first word when you're continuing a sentence, and no period
# when more of the sentence follows. Works in apps that share their text with screen readers.
smart_spacing = true

# Apply spoken corrections, like "Thursday, no, I meant Friday" or "scratch that", with a small
# model on this PC. It runs only when you correct yourself, and the text goes in as you said it
# if the model's edit adds a word or drops a "not".
natural_cleanup = true

# Lay messages out the way you'd type them: a greeting like "Hey Caden" on its own line with
# the sign-off under the message, a list said after a colon ("check these: sessions, GitHub,
# Jira") as bullets, and a break where you say "new line" or "new paragraph".
formatting = true

# Spell names and terms the way your screen does: while you talk, Presswrite reads the window
# you're dictating into, and a word that sounds like a name or term there, like "clawed" with
# Claude on screen, is written that way. What it reads stays in memory and is never saved.
screen_spelling = true

# When you fix a name or term in a dictation within 30 seconds, like "clawed" to Claude,
# remember it for next time. Learned spellings are in learned.txt beside this file; delete a
# line there to forget one.
learn_fixes = true

# Add a space after each dictation so the next one doesn't run into it.
trailing_space = true
"#;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub shortcut: String,
    pub mouse_shortcut: String,
    pub microphone: String,
    pub model: String,
    pub use_gpu: bool,
    pub beam_size: i32,
    pub vocabulary: String,
    pub live_preview: bool,
    pub overlay: String,
    pub insert: String,
    pub restore_clipboard: bool,
    pub smart_spacing: bool,
    pub natural_cleanup: bool,
    pub formatting: bool,
    pub screen_spelling: bool,
    pub learn_fixes: bool,
    pub trailing_space: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            shortcut: "Ctrl+Shift+Space".into(),
            mouse_shortcut: String::new(),
            microphone: String::new(),
            model: DEFAULT_MODEL.into(),
            use_gpu: true,
            beam_size: 5,
            vocabulary:
                "Wispr Flow, Claude Code, agentic coding, pull request, deployment, rollback,\n\
                         Trace Gains -> TraceGains, Trayskine's -> TraceGains\n"
                    .into(),
            live_preview: true,
            overlay: "captions".into(),
            insert: "paste".into(),
            restore_clipboard: true,
            smart_spacing: true,
            natural_cleanup: true,
            formatting: true,
            screen_spelling: true,
            learn_fixes: true,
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

    /// `insert = "type"`: type the text instead of pasting it.
    /// The overlay shows the preview as captions rather than the classic panel.
    pub fn captions(&self) -> bool {
        !self.overlay.trim().eq_ignore_ascii_case("classic")
    }

    pub fn types(&self) -> bool {
        self.insert.trim().eq_ignore_ascii_case("type")
    }

    pub fn model_path(&self, app_folder: &Path) -> PathBuf {
        resolve_model(&self.model, app_folder)
    }
}

/// Sets `key = value` (a string or a switch) in the settings file's text, keeping everything else,
/// comments included. Adds the line if the setting isn't there.
pub fn set_value(text: &str, key: &str, value: impl Into<toml::Value>) -> String {
    let line = format!("{key} = {}", value.into());
    let mut found = false;
    let mut lines: Vec<String> = text
        .lines()
        .map(|current| {
            let setting = current.trim_start();
            let is_key = setting
                .strip_prefix(key)
                .is_some_and(|rest| rest.trim_start().starts_with('='));
            if is_key && !found {
                found = true;
                line.clone()
            } else {
                current.to_string()
            }
        })
        .collect();
    if !found {
        lines.push(line);
    }
    lines.join("\n") + "\n"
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
    fn sets_one_value_and_keeps_the_rest() {
        let text =
            "# Examples: shortcut = \"F13\"\nshortcut = \"Ctrl+Shift+Space\"\nmodel = \"m\"\n";
        let changed = set_value(text, "shortcut", "Alt+D");
        assert_eq!(
            changed,
            "# Examples: shortcut = \"F13\"\nshortcut = \"Alt+D\"\nmodel = \"m\"\n"
        );
        let added = set_value(&changed, "mouse_shortcut", "Mouse4");
        assert!(added.ends_with("mouse_shortcut = \"Mouse4\"\n"));
        assert_eq!(Config::parse(&added).unwrap().mouse_shortcut, "Mouse4");
        // A microphone name with quotes stays valid TOML.
        let quoted = set_value("", "microphone", "Mic \"Pro\" (USB)");
        assert_eq!(
            Config::parse(&quoted).unwrap().microphone,
            "Mic \"Pro\" (USB)"
        );
        // A switch is written as a TOML boolean.
        let off = set_value("live_preview = true\n", "live_preview", false);
        assert_eq!(off, "live_preview = false\n");
        assert!(!Config::parse(&off).unwrap().live_preview);
        // A key that only starts the same way isn't touched.
        assert_eq!(
            set_value("shortcut_extra = 1\n", "shortcut", "F13"),
            "shortcut_extra = 1\nshortcut = \"F13\"\n"
        );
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
