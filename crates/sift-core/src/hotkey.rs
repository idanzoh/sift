//! Human-readable global hotkey bindings ("Alt+Space", "Ctrl+Shift+Space").
//!
//! Pure parsing/serialization lives here so the config file stays readable and testable without
//! Win32. `sift-platform` maps [`Key`] and [`Modifiers`] to `RegisterHotKey` arguments.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}

impl Modifiers {
    pub const NONE: Modifiers = Modifiers {
        ctrl: false,
        alt: false,
        shift: false,
        win: false,
    };
    pub const ALT: Modifiers = Modifiers {
        ctrl: false,
        alt: true,
        shift: false,
        win: false,
    };
    pub const CTRL: Modifiers = Modifiers {
        ctrl: true,
        alt: false,
        shift: false,
        win: false,
    };

    pub fn is_empty(&self) -> bool {
        !(self.ctrl || self.alt || self.shift || self.win)
    }

    pub fn count(&self) -> u8 {
        self.ctrl as u8 + self.alt as u8 + self.shift as u8 + self.win as u8
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    Space,
    Enter,
    Tab,
    Backspace,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    F(u8),
    Digit(u8),
    Letter(char),
    Punctuation(char),
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Key::Space => f.write_str("Space"),
            Key::Enter => f.write_str("Enter"),
            Key::Tab => f.write_str("Tab"),
            Key::Backspace => f.write_str("Backspace"),
            Key::Escape => f.write_str("Escape"),
            Key::Up => f.write_str("Up"),
            Key::Down => f.write_str("Down"),
            Key::Left => f.write_str("Left"),
            Key::Right => f.write_str("Right"),
            Key::Home => f.write_str("Home"),
            Key::End => f.write_str("End"),
            Key::PageUp => f.write_str("PageUp"),
            Key::PageDown => f.write_str("PageDown"),
            Key::Insert => f.write_str("Insert"),
            Key::Delete => f.write_str("Delete"),
            Key::F(n) => write!(f, "F{n}"),
            Key::Digit(d) => write!(f, "{d}"),
            Key::Letter(c) => write!(f, "{}", c.to_ascii_uppercase()),
            Key::Punctuation(c) => write!(f, "{c}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyParseError {
    pub input: String,
    pub reason: String,
}

impl fmt::Display for HotkeyParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.reason)
    }
}

impl std::error::Error for HotkeyParseError {}

fn err(input: &str, reason: impl Into<String>) -> HotkeyParseError {
    HotkeyParseError {
        input: input.to_string(),
        reason: reason.into(),
    }
}

fn parse_key(token: &str) -> Option<Key> {
    let lower = token.to_ascii_lowercase();
    let key = match lower.as_str() {
        "space" | "spacebar" => Key::Space,
        "enter" | "return" => Key::Enter,
        "tab" => Key::Tab,
        "backspace" => Key::Backspace,
        "esc" | "escape" => Key::Escape,
        "up" | "arrowup" => Key::Up,
        "down" | "arrowdown" => Key::Down,
        "left" | "arrowleft" => Key::Left,
        "right" | "arrowright" => Key::Right,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" | "pgup" => Key::PageUp,
        "pagedown" | "pgdn" => Key::PageDown,
        "insert" | "ins" => Key::Insert,
        "delete" | "del" => Key::Delete,
        _ => {
            let mut chars = token.chars();
            let first = chars.next()?;
            let rest = chars.as_str();
            if (first == 'f' || first == 'F') && !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
                let n: u8 = lower[1..].parse().ok()?;
                if (1..=24).contains(&n) {
                    Key::F(n)
                } else {
                    return None;
                }
            } else if token.len() == 1 && first.is_ascii_digit() {
                Key::Digit(first.to_digit(10)? as u8)
            } else if token.len() == 1 && first.is_ascii_alphabetic() {
                Key::Letter(first.to_ascii_uppercase())
            } else if token.len() == 1 && "`-=[]\\;',./".contains(first) {
                Key::Punctuation(first)
            } else {
                return None;
            }
        }
    };
    Some(key)
}

/// A parsed global hotkey: at least one modifier plus a non-modifier key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HotkeyBinding {
    pub modifiers: Modifiers,
    pub key: Key,
}

impl HotkeyBinding {
    pub const fn new(modifiers: Modifiers, key: Key) -> Self {
        Self { modifiers, key }
    }

    /// The product default: `Alt+Space`.
    pub const fn alt_space() -> Self {
        Self::new(Modifiers::ALT, Key::Space)
    }
}

impl Default for HotkeyBinding {
    fn default() -> Self {
        Self::alt_space()
    }
}

impl fmt::Display for HotkeyBinding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts: Vec<String> = Vec::with_capacity(5);
        if self.modifiers.ctrl {
            parts.push("Ctrl".into());
        }
        if self.modifiers.alt {
            parts.push("Alt".into());
        }
        if self.modifiers.shift {
            parts.push("Shift".into());
        }
        if self.modifiers.win {
            parts.push("Win".into());
        }
        parts.push(self.key.to_string());
        f.write_str(&parts.join("+"))
    }
}

impl FromStr for HotkeyBinding {
    type Err = HotkeyParseError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err(err(input, "binding is empty; expected e.g. \"Alt+Space\""));
        }
        let tokens: Vec<&str> = trimmed.split('+').map(str::trim).collect();
        if tokens.iter().any(|t| t.is_empty()) {
            return Err(err(input, "binding has an empty part; expected e.g. \"Alt+Space\""));
        }
        let mut modifiers = Modifiers::NONE;
        let mut key: Option<Key> = None;
        for (index, token) in tokens.iter().enumerate() {
            let is_last = index + 1 == tokens.len();
            let modifier = match token.to_ascii_lowercase().as_str() {
                "ctrl" | "control" | "ctl" => Some(0u8),
                "alt" | "option" | "opt" => Some(1),
                "shift" => Some(2),
                "win" | "windows" | "super" | "meta" | "cmd" => Some(3),
                _ => None,
            };
            if let Some(which) = modifier {
                if is_last {
                    return Err(err(input, "binding ends with a modifier; add a key such as Space"));
                }
                let slot = match which {
                    0 => &mut modifiers.ctrl,
                    1 => &mut modifiers.alt,
                    2 => &mut modifiers.shift,
                    _ => &mut modifiers.win,
                };
                if *slot {
                    return Err(err(input, format!("modifier \"{token}\" is repeated")));
                }
                *slot = true;
            } else if is_last {
                key = Some(parse_key(token).ok_or_else(|| {
                    err(input, format!("unknown key \"{token}\""))
                })?);
            } else {
                return Err(err(input, format!("unknown modifier \"{token}\"")));
            }
        }
        let key = key.ok_or_else(|| err(input, "binding has no key"))?;
        if modifiers.is_empty() {
            return Err(err(
                input,
                "global hotkeys need at least one modifier (Ctrl, Alt, Shift or Win)",
            ));
        }
        Ok(HotkeyBinding { modifiers, key })
    }
}

impl Serialize for HotkeyBinding {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for HotkeyBinding {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        HotkeyBinding::from_str(&raw).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_binding_is_alt_space() {
        let binding = HotkeyBinding::default();
        assert_eq!(binding.to_string(), "Alt+Space");
        assert_eq!(binding, HotkeyBinding::alt_space());
    }

    #[test]
    fn parses_case_insensitively_and_normalizes_display() {
        let binding: HotkeyBinding = "alt+space".parse().unwrap();
        assert_eq!(binding, HotkeyBinding::new(Modifiers::ALT, Key::Space));
        assert_eq!(binding.to_string(), "Alt+Space");

        let binding: HotkeyBinding = "shift + ctrl + k".parse().unwrap();
        assert!(binding.modifiers.ctrl && binding.modifiers.shift && !binding.modifiers.alt);
        assert_eq!(binding.key, Key::Letter('K'));
        assert_eq!(binding.to_string(), "Ctrl+Shift+K");
    }

    #[test]
    fn parses_every_modifier_family_and_aliases() {
        let binding: HotkeyBinding = "Win+Alt+F12".parse().unwrap();
        assert!(binding.modifiers.win && binding.modifiers.alt);
        assert_eq!(binding.key, Key::F(12));

        let binding: HotkeyBinding = "Cmd+Option+Space".parse().unwrap();
        assert!(binding.modifiers.win && binding.modifiers.alt);
        assert_eq!(binding.to_string(), "Alt+Win+Space");

        let binding: HotkeyBinding = "Control+Shift+7".parse().unwrap();
        assert_eq!(binding.key, Key::Digit(7));
    }

    #[test]
    fn rejects_invalid_bindings() {
        for bad in [
            "",
            "   ",
            "Space",
            "Alt+",
            "+Space",
            "Alt+Alt+Space",
            "Alt+NotAKey",
            "Alt+Space+Enter",
            "Ctrl+Shift",
            "Alt+F25",
            "Hyper+Space",
        ] {
            let parsed = bad.parse::<HotkeyBinding>();
            assert!(parsed.is_err(), "{bad:?} should be rejected, got {parsed:?}");
            if let Err(e) = parsed {
                assert!(!e.reason.is_empty());
            }
        }
    }

    #[test]
    fn display_round_trips_through_parse() {
        for text in [
            "Alt+Space",
            "Ctrl+Alt+Space",
            "Ctrl+Shift+Space",
            "Alt+Win+F5",
            "Ctrl+Alt+Shift+Win+Enter",
            "Ctrl+`",
            "Alt+-",
        ] {
            let binding: HotkeyBinding = text.parse().unwrap();
            let printed = binding.to_string();
            let reparsed: HotkeyBinding = printed.parse().unwrap();
            assert_eq!(binding, reparsed);
        }
    }

    #[test]
    fn serde_uses_human_readable_strings() {
        let binding = HotkeyBinding::alt_space();
        let json = serde_json::to_string(&binding).unwrap();
        assert_eq!(json, "\"Alt+Space\"");
        let back: HotkeyBinding = serde_json::from_str(&json).unwrap();
        assert_eq!(back, binding);
        assert!(serde_json::from_str::<HotkeyBinding>("\"Space\"").is_err());
    }
}
