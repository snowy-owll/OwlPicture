//! Key combinations and the actions they start. Keys are Windows virtual
//! key codes, so the bindings work in any keyboard layout.

use std::fmt;

use crate::lang::t;

/// A double click, which has no virtual key code. The other mouse buttons
/// have (4 to 6).
pub const DOUBLE_CLICK: u16 = 0x100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chord {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: u16,
}

/// Names used in the settings file. The first name of a key is the one shown.
const NAMES: &[(&str, u16)] = &[
    ("Left", 0x25),
    ("Up", 0x26),
    ("Right", 0x27),
    ("Down", 0x28),
    ("PageUp", 0x21),
    ("PageDown", 0x22),
    ("End", 0x23),
    ("Home", 0x24),
    ("Insert", 0x2D),
    ("Delete", 0x2E),
    ("Space", 0x20),
    ("Enter", 0x0D),
    ("Escape", 0x1B),
    ("Esc", 0x1B),
    ("Tab", 0x09),
    ("Backspace", 0x08),
    ("Pause", 0x13),
    ("Plus", 0xBB),
    ("Minus", 0xBD),
    ("Comma", 0xBC),
    ("Period", 0xBE),
    ("Semicolon", 0xBA),
    ("Slash", 0xBF),
    ("Backquote", 0xC0),
    ("BracketLeft", 0xDB),
    ("Backslash", 0xDC),
    ("BracketRight", 0xDD),
    ("Quote", 0xDE),
    ("NumMultiply", 0x6A),
    ("NumPlus", 0x6B),
    ("NumMinus", 0x6D),
    ("NumDecimal", 0x6E),
    ("NumDivide", 0x6F),
    ("BrowserBack", 0xA6),
    ("BrowserForward", 0xA7),
    ("MouseMiddle", 0x04),
    ("MouseBack", 0x05),
    ("MouseForward", 0x06),
    ("DoubleClick", DOUBLE_CLICK),
];

impl Chord {
    pub fn parse(text: &str) -> Option<Chord> {
        let mut chord = Chord {
            ctrl: false,
            shift: false,
            alt: false,
            key: 0,
        };
        let mut parts = text.split('+').map(str::trim).peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                chord.key = key_code(part)?;
            } else if part.eq_ignore_ascii_case("ctrl") {
                chord.ctrl = true;
            } else if part.eq_ignore_ascii_case("shift") {
                chord.shift = true;
            } else if part.eq_ignore_ascii_case("alt") {
                chord.alt = true;
            } else {
                return None;
            }
        }
        Some(chord)
    }
}

impl Chord {
    /// The combination as the menu and the settings window show it.
    pub fn pretty(self) -> String {
        let mut out = String::new();
        for (on, name) in [
            (self.ctrl, "Ctrl + "),
            (self.shift, "Shift + "),
            (self.alt, "Alt + "),
        ] {
            if on {
                out.push_str(name);
            }
        }
        let name = match self.key {
            0x25 => "←",
            0x26 => "↑",
            0x27 => "→",
            0x28 => "↓",
            0x21 => "Page Up",
            0x22 => "Page Down",
            0x20 => t().space,
            0x1B => "Esc",
            0xBB => "+",
            0xBD => "−",
            0xBC => ",",
            0xBE => ".",
            0x6A => "Num ×",
            0x6B => "Num +",
            0x6D => "Num −",
            0x6F => "Num ÷",
            0x04 => t().mouse_middle,
            0x05 => t().mouse_back,
            0x06 => t().mouse_forward,
            DOUBLE_CLICK => t().double_click,
            _ => "",
        };
        if let 0x60..=0x69 = self.key {
            out.push_str(&format!("Num {}", self.key - 0x60));
        } else if name.is_empty() {
            let bare = Chord {
                ctrl: false,
                shift: false,
                alt: false,
                key: self.key,
            };
            out.push_str(&bare.to_string());
        } else {
            out.push_str(name);
        }
        out
    }
}

/// Whether the key only modifies others and cannot end a combination.
pub fn is_modifier(key: u16) -> bool {
    matches!(key, 0x10..=0x12 | 0x14 | 0x5B | 0x5C | 0x90 | 0x91 | 0xA0..=0xA5)
}

fn key_code(name: &str) -> Option<u16> {
    if let Some(&(_, code)) = NAMES.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
        return Some(code);
    }
    let upper = name.to_ascii_uppercase();
    if let [c @ (b'0'..=b'9' | b'A'..=b'Z')] = upper.as_bytes() {
        return Some(u16::from(*c));
    }
    let number = |prefix: &str| upper.strip_prefix(prefix)?.parse::<u16>().ok();
    if let Some(n) = number("NUM").filter(|n| *n <= 9) {
        return Some(0x60 + n);
    }
    if let Some(n) = number("F").filter(|n| (1..=24).contains(n)) {
        return Some(0x70 + n - 1);
    }
    // Keys without a name are written by code: "Key173".
    number("KEY").filter(|n| (1..=0xFE).contains(n))
}

impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, name) in [
            (self.ctrl, "Ctrl+"),
            (self.shift, "Shift+"),
            (self.alt, "Alt+"),
        ] {
            if on {
                f.write_str(name)?;
            }
        }
        if let Some((name, _)) = NAMES.iter().find(|(_, code)| *code == self.key) {
            return f.write_str(name);
        }
        match self.key {
            k @ (0x30..=0x39 | 0x41..=0x5A) => write!(f, "{}", char::from(k as u8)),
            k @ 0x60..=0x69 => write!(f, "Num{}", k - 0x60),
            k @ 0x70..=0x87 => write!(f, "F{}", k - 0x70 + 1),
            k => write!(f, "Key{k}"),
        }
    }
}

/// `Left, Ctrl+P`: a list as the settings file holds it. Unknown names are
/// left out.
pub fn parse_list(text: &str) -> Vec<Chord> {
    let mut out = Vec::new();
    for chord in text.split(',').filter_map(Chord::parse) {
        if !out.contains(&chord) {
            out.push(chord);
        }
    }
    out
}

pub fn list_text(chords: &[Chord]) -> String {
    let names: Vec<String> = chords.iter().map(Chord::to_string).collect();
    names.join(", ")
}

macro_rules! actions {
    ($($id:ident $key:literal $default:literal;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Action { $($id),* }

        impl Action {
            pub const ALL: &[Action] = &[$(Action::$id),*];

            /// The name in the settings file.
            pub fn key(self) -> &'static str {
                match self { $(Action::$id => $key),* }
            }

            /// The name in the menu and the settings window.
            pub fn title(self) -> &'static str {
                (t().action)(self)
            }

            pub fn default_chords(self) -> Vec<Chord> {
                parse_list(match self { $(Action::$id => $default),* })
            }
        }
    };
}

actions! {
    Next "next" "Right, PageDown, Space, MouseForward";
    Previous "previous" "Left, PageUp, Backspace, MouseBack";
    First "first" "Home";
    Last "last" "End";
    RotateRight "rotate-right" "R, Ctrl+Right";
    RotateLeft "rotate-left" "L, Ctrl+Left";
    ZoomIn "zoom-in" "Plus, NumPlus, Up";
    ZoomOut "zoom-out" "Minus, NumMinus, Down";
    ZoomFit "zoom-fit" "0, Num0, NumMultiply";
    ZoomActual "zoom-actual" "1, Num1, NumDivide";
    Info "info" "I, Alt+Enter";
    Fullscreen "fullscreen" "Enter, F11, DoubleClick";
    Pause "pause" "P";
    CopyFile "copy-file" "Ctrl+C";
    CopyPicture "copy-picture" "Ctrl+Shift+C";
    Open "open" "Ctrl+O";
    Reload "reload" "F5";
    Settings "settings" "F12, Ctrl+Comma";
    Close "close" "Escape, Ctrl+W";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chords_round_trip() {
        for text in [
            "A",
            "7",
            "F1",
            "F24",
            "Num5",
            "Ctrl+Shift+Alt+Left",
            "Ctrl+Plus",
            "Ctrl+Comma",
            "MouseBack",
            "DoubleClick",
            "Key173",
        ] {
            assert_eq!(Chord::parse(text).unwrap().to_string(), text);
        }
        assert_eq!(Chord::parse("ctrl + esc"), Chord::parse("Ctrl+Escape"));
        for bad in ["", "Ctrl+", "Foo", "Foo+A", "F25", "Num10", "Key0", "Я"] {
            assert_eq!(Chord::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn every_key_code_has_a_readable_name() {
        for key in (1..=0xFE).chain([DOUBLE_CLICK]) {
            let chord = Chord {
                ctrl: false,
                shift: false,
                alt: false,
                key,
            };
            assert_eq!(Chord::parse(&chord.to_string()), Some(chord));
        }
    }

    #[test]
    fn defaults_are_valid_and_do_not_clash() {
        let mut seen = Vec::new();
        for action in Action::ALL {
            let chords = action.default_chords();
            assert!(!chords.is_empty(), "{action:?}");
            for c in chords {
                assert!(!seen.contains(&c), "{c} is bound twice");
                seen.push(c);
            }
        }
    }
}
