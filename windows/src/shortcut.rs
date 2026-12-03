//! Parses shortcuts written as text in the config file, such as
//! `Ctrl+Shift+Space`, `F13`, `CapsLock` or `RightCtrl`. Keys are Windows
//! virtual-key codes; this module only parses, so it is tested on any OS.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub key: u16,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub win: bool,
    pub label: String,
}

pub const VK_ESCAPE: u16 = 0x1B;

const NAMED_KEYS: &[(&str, u16)] = &[
    ("space", 0x20),
    ("tab", 0x09),
    ("enter", 0x0D),
    ("backspace", 0x08),
    ("pause", 0x13),
    ("capslock", 0x14),
    ("pageup", 0x21),
    ("pagedown", 0x22),
    ("end", 0x23),
    ("home", 0x24),
    ("insert", 0x2D),
    ("delete", 0x2E),
    ("apps", 0x5D),
    ("menu", 0x5D),
    ("scrolllock", 0x91),
    ("rightshift", 0xA1),
    ("rightctrl", 0xA3),
    ("rightalt", 0xA5),
    ("backquote", 0xC0),
    ("`", 0xC0),
];

impl Shortcut {
    pub fn parse(text: &str) -> Result<Self, String> {
        let parts: Vec<&str> = text
            .split('+')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .collect();
        let Some((key_name, modifiers)) = parts.split_last() else {
            return Err("The shortcut is empty.".into());
        };
        let mut shortcut = Shortcut {
            key: 0,
            ctrl: false,
            shift: false,
            alt: false,
            win: false,
            label: String::new(),
        };
        for modifier in modifiers {
            match modifier.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => shortcut.ctrl = true,
                "shift" => shortcut.shift = true,
                "alt" => shortcut.alt = true,
                "win" | "windows" | "super" => shortcut.win = true,
                other => {
                    return Err(format!(
                        "“{other}” is not a modifier. Use Ctrl, Shift, Alt or Win."
                    ));
                }
            }
        }
        shortcut.key = key_code(key_name)
            .ok_or_else(|| format!("Presswrite doesn’t recognize the key “{key_name}”."))?;
        if shortcut.key == VK_ESCAPE {
            return Err("Escape cancels a dictation, so it can’t start one.".into());
        }
        if shortcut.is_standalone_modifier() && shortcut.has_modifiers() {
            return Err("Use RightCtrl, RightAlt or RightShift on its own.".into());
        }
        let mut label: Vec<String> = Vec::new();
        for (on, name) in [
            (shortcut.ctrl, "Ctrl"),
            (shortcut.shift, "Shift"),
            (shortcut.alt, "Alt"),
            (shortcut.win, "Win"),
        ] {
            if on {
                label.push(name.into());
            }
        }
        label.push(display_name(shortcut.key, key_name));
        shortcut.label = label.join("+");
        Ok(shortcut)
    }

    pub fn has_modifiers(&self) -> bool {
        self.ctrl || self.shift || self.alt || self.win
    }

    pub fn is_standalone_modifier(&self) -> bool {
        matches!(self.key, 0xA1 | 0xA3 | 0xA5)
    }

    /// Alt or Win alone, released after a swallowed key, opens the menu bar or
    /// Start. A harmless extra key event in between prevents that.
    pub fn needs_menu_mask(&self) -> bool {
        self.alt || self.win
    }
}

fn key_code(name: &str) -> Option<u16> {
    let lower = name.to_ascii_lowercase();
    if let Some(&(_, code)) = NAMED_KEYS.iter().find(|(n, _)| *n == lower) {
        return Some(code);
    }
    let bytes = lower.as_bytes();
    if bytes.len() == 1 && (bytes[0].is_ascii_alphabetic() || bytes[0].is_ascii_digit()) {
        return Some(bytes[0].to_ascii_uppercase() as u16);
    }
    if let Some(number) = lower.strip_prefix('f').and_then(|n| n.parse::<u16>().ok())
        && (1..=24).contains(&number)
    {
        return Some(0x70 + number - 1);
    }
    None
}

fn display_name(code: u16, typed: &str) -> String {
    match code {
        0x20 => "Space".into(),
        0x14 => "CapsLock".into(),
        0xA1 => "RightShift".into(),
        0xA3 => "RightCtrl".into(),
        0xA5 => "RightAlt".into(),
        0x70..=0x87 => format!("F{}", code - 0x70 + 1),
        0x41..=0x5A | 0x30..=0x39 => (code as u8 as char).to_string(),
        _ => typed.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::Shortcut;

    #[test]
    fn parses_common_shortcuts() {
        let s = Shortcut::parse("Ctrl+Shift+Space").unwrap();
        assert_eq!(
            (s.key, s.ctrl, s.shift, s.alt, s.win),
            (0x20, true, true, false, false)
        );
        assert_eq!(s.label, "Ctrl+Shift+Space");
        assert_eq!(Shortcut::parse("f13").unwrap().key, 0x7C);
        assert_eq!(Shortcut::parse(" alt + d ").unwrap().label, "Alt+D");
        assert_eq!(Shortcut::parse("RightCtrl").unwrap().key, 0xA3);
        assert_eq!(Shortcut::parse("CapsLock").unwrap().label, "CapsLock");
        assert!(Shortcut::parse("Win+Space").unwrap().needs_menu_mask());
    }

    #[test]
    fn rejects_bad_shortcuts() {
        assert!(Shortcut::parse("").is_err());
        assert!(Shortcut::parse("Escape").is_err());
        assert!(Shortcut::parse("Ctrl+Escape").is_err());
        assert!(Shortcut::parse("Hyper+Space").is_err());
        assert!(Shortcut::parse("Ctrl+Banana").is_err());
        assert!(Shortcut::parse("Shift+RightCtrl").is_err());
        assert!(Shortcut::parse("F25").is_err());
    }
}
