//! Parses shortcuts written as text in the config file, such as
//! `Ctrl+Shift+Space`, `F13`, `CapsLock` or `RightCtrl`, and mouse shortcuts
//! such as `Mouse4` or `Ctrl+LeftClick`. Keys are Windows virtual-key codes;
//! this module only parses, so it is tested on any OS.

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
    ("leftshift", 0xA0),
    ("rightshift", 0xA1),
    ("leftctrl", 0xA2),
    ("rightctrl", 0xA3),
    ("leftalt", 0xA4),
    ("rightalt", 0xA5),
    ("leftwin", 0x5B),
    ("rightwin", 0x5C),
    // Keys that mouse software often sends for extra buttons.
    ("browserback", 0xA6),
    ("browserforward", 0xA7),
    ("backquote", 0xC0),
    ("`", 0xC0),
];

/// Ctrl, Shift, Alt and Win, in that order.
type Modifiers = [bool; 4];
const MODIFIER_NAMES: [&str; 4] = ["Ctrl", "Shift", "Alt", "Win"];

/// Splits `Ctrl+Shift+Space` into its modifiers and the last part.
fn split(text: &str) -> Result<(Modifiers, &str), String> {
    let parts: Vec<&str> = text
        .split('+')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    let Some((last, names)) = parts.split_last() else {
        return Err("The shortcut is empty.".into());
    };
    let mut modifiers = [false; 4];
    for name in names {
        let index = match name.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => 0,
            "shift" => 1,
            "alt" => 2,
            "win" | "windows" | "super" => 3,
            other => {
                return Err(format!(
                    "“{other}” is not a modifier. Use Ctrl, Shift, Alt or Win."
                ));
            }
        };
        modifiers[index] = true;
    }
    Ok((modifiers, last))
}

/// "Ctrl+Shift+" followed by `last`.
fn label(modifiers: Modifiers, last: &str) -> String {
    let mut parts: Vec<&str> = MODIFIER_NAMES
        .iter()
        .zip(modifiers)
        .filter(|(_, on)| *on)
        .map(|(name, _)| *name)
        .collect();
    parts.push(last);
    parts.join("+")
}

impl Shortcut {
    pub fn parse(text: &str) -> Result<Self, String> {
        let ([ctrl, shift, alt, win], key_name) = split(text)?;
        let mut shortcut = Shortcut {
            key: 0,
            ctrl,
            shift,
            alt,
            win,
            label: String::new(),
        };
        shortcut.key = key_code(key_name)
            .ok_or_else(|| format!("Presswrite doesn’t recognize the key “{key_name}”."))?;
        if shortcut.key == VK_ESCAPE {
            return Err("Escape cancels a dictation, so it can’t start one.".into());
        }
        if shortcut.is_standalone_modifier() && shortcut.has_modifiers() {
            return Err("Use a modifier key like LeftCtrl or RightAlt on its own.".into());
        }
        shortcut.label = label(
            [ctrl, shift, alt, win],
            &display_name(shortcut.key, key_name),
        );
        Ok(shortcut)
    }

    /// The shortcut for a key pressed with these modifiers, as the shortcut
    /// picker records it. Fails for keys a shortcut can't use.
    pub fn from_key(key: u16, [ctrl, shift, alt, win]: Modifiers) -> Result<Self, String> {
        let name = key_name(key).ok_or("Presswrite can’t use that key. Try another.")?;
        Self::parse(&label([ctrl, shift, alt, win], &name))
    }

    pub fn has_modifiers(&self) -> bool {
        self.ctrl || self.shift || self.alt || self.win
    }

    /// A modifier key on its own, like LeftCtrl. It isn't swallowed, so Ctrl
    /// still works in Ctrl+C: pressing another key while holding it cancels
    /// the dictation instead (see `hook`).
    pub fn is_standalone_modifier(&self) -> bool {
        is_modifier(self.key)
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

/// Ctrl, Shift, Alt or Win, left or right.
pub fn is_modifier(key: u16) -> bool {
    matches!(key, 0x10..=0x12 | 0xA0..=0xA5 | 0x5B | 0x5C)
}

/// The name `parse` reads for a key code.
fn key_name(code: u16) -> Option<String> {
    match code {
        0x70..=0x87 => Some(format!("F{}", code - 0x70 + 1)),
        0x41..=0x5A | 0x30..=0x39 => Some((code as u8 as char).to_string()),
        _ => NAMED_KEYS
            .iter()
            .find(|(_, c)| *c == code)
            .map(|(name, _)| display_name(code, name)),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    /// The back side button, XBUTTON1.
    Back,
    /// The forward side button, XBUTTON2.
    Forward,
}

/// What the mouse shortcut listens for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    Button(MouseButton),
    /// The key that mouse software (Logitech Options+, G Hub and the like)
    /// sends for an extra button, such as BrowserBack or F13.
    Key(u16),
}

/// A mouse button that starts dictation, held like the keyboard shortcut.
/// Written `Mouse4` (back side button), `Mouse5` (forward), `MiddleClick`,
/// or with a modifier: left and right clicks need one, like `Ctrl+LeftClick`.
/// It can also be the key a mouse button sends, like `BrowserBack` or `F13`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MouseShortcut {
    pub trigger: Trigger,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub win: bool,
    pub label: String,
}

const MOUSE_BUTTONS: &[(&str, MouseButton)] = &[
    ("Mouse4", MouseButton::Back),
    ("Mouse5", MouseButton::Forward),
    ("MiddleClick", MouseButton::Middle),
    ("LeftClick", MouseButton::Left),
    ("RightClick", MouseButton::Right),
];

impl MouseShortcut {
    pub fn parse(text: &str) -> Result<Self, String> {
        let ([ctrl, shift, alt, win], name) = split(text)?;
        let found = MOUSE_BUTTONS
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .or(match name.to_ascii_lowercase().as_str() {
                "back" | "xbutton1" => Some(&MOUSE_BUTTONS[0]),
                "forward" | "xbutton2" => Some(&MOUSE_BUTTONS[1]),
                "middle" | "mouse3" => Some(&MOUSE_BUTTONS[2]),
                _ => None,
            });
        let Some(&(canonical, button)) = found else {
            // A key that mouse software sends for an extra button.
            let key = Shortcut::parse(text).map_err(|_| {
                format!(
                    "“{name}” isn’t a mouse button or key. Use Mouse4, Mouse5, MiddleClick, \
                     a key like F13, or Ctrl+LeftClick."
                )
            })?;
            return Ok(Self {
                trigger: Trigger::Key(key.key),
                ctrl,
                shift,
                alt,
                win,
                label: key.label,
            });
        };
        let modified = ctrl || shift || alt || win;
        if matches!(button, MouseButton::Left | MouseButton::Right) && !modified {
            return Err(format!(
                "{canonical} needs a modifier, like Ctrl+{canonical}, or every click would start dictation."
            ));
        }
        Ok(Self {
            trigger: Trigger::Button(button),
            ctrl,
            shift,
            alt,
            win,
            label: label([ctrl, shift, alt, win], canonical),
        })
    }

    pub fn from_button(button: MouseButton, modifiers: Modifiers) -> Result<Self, String> {
        let name = MOUSE_BUTTONS
            .iter()
            .find(|(_, b)| *b == button)
            .map_or("", |(name, _)| *name);
        Self::parse(&label(modifiers, name))
    }

    /// The mouse shortcut for a key that mouse software sent.
    pub fn from_key(key: u16, modifiers: Modifiers) -> Result<Self, String> {
        Self::parse(&Shortcut::from_key(key, modifiers)?.label)
    }
}

fn display_name(code: u16, typed: &str) -> String {
    match code {
        0x20 => "Space".into(),
        0x14 => "CapsLock".into(),
        0xA0 => "LeftShift".into(),
        0xA1 => "RightShift".into(),
        0xA2 => "LeftCtrl".into(),
        0xA3 => "RightCtrl".into(),
        0xA4 => "LeftAlt".into(),
        0xA5 => "RightAlt".into(),
        0x5B => "LeftWin".into(),
        0x5C => "RightWin".into(),
        0xA6 => "BrowserBack".into(),
        0xA7 => "BrowserForward".into(),
        0x09 => "Tab".into(),
        0x0D => "Enter".into(),
        0x08 => "Backspace".into(),
        0x13 => "Pause".into(),
        0x21 => "PageUp".into(),
        0x22 => "PageDown".into(),
        0x23 => "End".into(),
        0x24 => "Home".into(),
        0x2D => "Insert".into(),
        0x2E => "Delete".into(),
        0x5D => "Apps".into(),
        0x91 => "ScrollLock".into(),
        0xC0 => "Backquote".into(),
        0x70..=0x87 => format!("F{}", code - 0x70 + 1),
        0x41..=0x5A | 0x30..=0x39 => (code as u8 as char).to_string(),
        _ => typed.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{MouseButton, MouseShortcut, Shortcut, Trigger};

    #[test]
    fn mouse_shortcuts() {
        let back = MouseShortcut::parse("mouse4").unwrap();
        assert_eq!(
            (back.trigger, back.label.as_str()),
            (Trigger::Button(MouseButton::Back), "Mouse4")
        );
        assert_eq!(MouseShortcut::parse("Forward").unwrap().label, "Mouse5");
        let click = MouseShortcut::parse("ctrl+leftclick").unwrap();
        assert!(click.ctrl && click.trigger == Trigger::Button(MouseButton::Left));
        assert_eq!(click.label, "Ctrl+LeftClick");
        assert!(MouseShortcut::parse("LeftClick").is_err());
        assert!(MouseShortcut::parse("Mouse9").is_err());
        // Keys that mouse software sends for extra buttons.
        let key = MouseShortcut::parse("browserback").unwrap();
        assert_eq!(
            (key.trigger, key.label.as_str()),
            (Trigger::Key(0xA6), "BrowserBack")
        );
        assert_eq!(
            MouseShortcut::from_key(0x7E, [false; 4]).unwrap().label,
            "F15"
        );
        assert_eq!(
            MouseShortcut::from_button(MouseButton::Middle, [false, true, false, false])
                .unwrap()
                .label,
            "Shift+MiddleClick"
        );
    }

    #[test]
    fn recorded_keys_round_trip() {
        let s = Shortcut::from_key(0x20, [true, true, false, false]).unwrap();
        assert_eq!(s, Shortcut::parse("Ctrl+Shift+Space").unwrap());
        assert_eq!(Shortcut::from_key(0x7C, [false; 4]).unwrap().label, "F13");
        assert_eq!(
            Shortcut::from_key(0xA3, [false; 4]).unwrap().label,
            "RightCtrl"
        );
        assert_eq!(
            Shortcut::from_key(0xA2, [false; 4]).unwrap().label,
            "LeftCtrl"
        );
        assert!(Shortcut::parse("LeftWin").unwrap().is_standalone_modifier());
        assert!(Shortcut::parse("Shift+LeftCtrl").is_err());
        assert_eq!(
            Shortcut::from_key(0x2E, [true, false, true, false])
                .unwrap()
                .label,
            "Ctrl+Alt+Delete"
        );
        assert!(Shortcut::from_key(0x1B, [false; 4]).is_err()); // Escape
        assert!(Shortcut::from_key(0xFF, [false; 4]).is_err());
    }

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
        assert!(Shortcut::parse("Win+Space").unwrap().has_modifiers());
        assert!(!Shortcut::parse("F13").unwrap().has_modifiers());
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
