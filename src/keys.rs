//! Key events: the canonical form shared by the input parser, the keymap and
//! the PTY encoder.
//!
//! Canonical form:
//! - letters are lowercase, with `SHIFT` set when shifted (`H` -> `h` + SHIFT);
//! - shifted symbols are the symbol itself without `SHIFT` (`shift+1` -> `!`),
//!   using a US layout table, because that is what legacy terminals send;
//! - control characters become their letter + `CTRL` (`0x08` -> `h` + CTRL).

use std::fmt;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Mods(pub u8);

impl Mods {
    pub const NONE: Mods = Mods(0);
    pub const SHIFT: Mods = Mods(1);
    pub const ALT: Mods = Mods(2);
    pub const CTRL: Mods = Mods(4);
    pub const SUPER: Mods = Mods(8);

    pub fn contains(self, other: Mods) -> bool {
        self.0 & other.0 == other.0
    }
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
    pub fn remove(self, other: Mods) -> Mods {
        Mods(self.0 & !other.0)
    }
    /// xterm modifier parameter: 1 + shift(1) + alt(2) + ctrl(4) + super(8).
    pub fn xterm_param(self) -> u8 {
        1 + self.0
    }
    pub fn from_xterm_param(p: u16) -> Mods {
        Mods((p.saturating_sub(1) & 0x0f) as u8)
    }
}

impl std::ops::BitOr for Mods {
    type Output = Mods;
    fn bitor(self, rhs: Mods) -> Mods {
        Mods(self.0 | rhs.0)
    }
}

impl std::ops::BitOrAssign for Mods {
    fn bitor_assign(&mut self, rhs: Mods) {
        self.0 |= rhs.0;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Char(char),
    Enter,
    Tab,
    Backspace,
    Esc,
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyEvent {
    pub key: Key,
    pub mods: Mods,
}

impl KeyEvent {
    pub const fn new(key: Key, mods: Mods) -> KeyEvent {
        KeyEvent { key, mods }
    }
    pub fn plain(key: Key) -> KeyEvent {
        KeyEvent { key, mods: Mods::NONE }
    }

    /// Bring a key into canonical form (see module docs).
    pub fn canonical(self) -> KeyEvent {
        let mut ev = self;
        if let Key::Char(c) = ev.key {
            if c.is_ascii_uppercase() {
                ev.key = Key::Char(c.to_ascii_lowercase());
                ev.mods |= Mods::SHIFT;
            } else if ev.mods.contains(Mods::SHIFT)
                && let Some(s) = shifted_symbol(c)
            {
                ev.key = Key::Char(s);
                ev.mods = ev.mods.remove(Mods::SHIFT);
            }
        }
        ev
    }
}

const SHIFT_PAIRS: &[(char, char)] = &[
    ('1', '!'), ('2', '@'), ('3', '#'), ('4', '$'), ('5', '%'), ('6', '^'),
    ('7', '&'), ('8', '*'), ('9', '('), ('0', ')'), ('-', '_'), ('=', '+'),
    ('[', '{'), (']', '}'), ('\\', '|'), (';', ':'), ('\'', '"'), (',', '<'),
    ('.', '>'), ('/', '?'), ('`', '~'),
];

/// US layout: the character produced by shift + `c`.
pub fn shifted_symbol(c: char) -> Option<char> {
    SHIFT_PAIRS.iter().find(|(a, _)| *a == c).map(|(_, b)| *b)
}

/// Inverse of `shifted_symbol`.
pub fn unshifted_symbol(c: char) -> Option<char> {
    SHIFT_PAIRS.iter().find(|(_, b)| *b == c).map(|(a, _)| *a)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChordError(pub String);

impl fmt::Display for ChordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Parse a modifier name. `mod` is resolved by the caller.
pub fn parse_mod(name: &str) -> Option<Mods> {
    match name.to_ascii_lowercase().as_str() {
        "shift" => Some(Mods::SHIFT),
        "alt" | "meta" | "opt" | "option" => Some(Mods::ALT),
        "ctrl" | "control" | "c" => Some(Mods::CTRL),
        "super" | "cmd" | "win" | "logo" => Some(Mods::SUPER),
        _ => None,
    }
}

pub fn parse_key_name(name: &str) -> Option<Key> {
    let lower = name.to_ascii_lowercase();
    let key = match lower.as_str() {
        "enter" | "return" | "ret" | "cr" => Key::Enter,
        "tab" => Key::Tab,
        "backspace" | "bs" => Key::Backspace,
        "esc" | "escape" => Key::Esc,
        "up" => Key::Up,
        "down" => Key::Down,
        "left" => Key::Left,
        "right" => Key::Right,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" | "pgup" => Key::PageUp,
        "pagedown" | "pgdn" | "pgdown" => Key::PageDown,
        "insert" | "ins" => Key::Insert,
        "delete" | "del" => Key::Delete,
        "space" | "spc" => Key::Char(' '),
        "minus" => Key::Char('-'),
        "plus" => Key::Char('+'),
        "equal" | "equals" => Key::Char('='),
        "grave" | "backtick" => Key::Char('`'),
        "comma" => Key::Char(','),
        "period" | "dot" => Key::Char('.'),
        "slash" => Key::Char('/'),
        "backslash" => Key::Char('\\'),
        "semicolon" => Key::Char(';'),
        "bracketleft" | "lbracket" => Key::Char('['),
        "bracketright" | "rbracket" => Key::Char(']'),
        _ => {
            if let Some(n) = lower.strip_prefix('f').and_then(|n| n.parse::<u8>().ok())
                && (1..=12).contains(&n)
            {
                return Some(Key::F(n));
            }
            let mut chars = name.chars();
            let c = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            Key::Char(c)
        }
    };
    Some(key)
}

/// Parse one chord such as `mod+shift+h`, `ctrl+a`, `alt+Enter`.
/// `modkey` is what `mod` stands for.
pub fn parse_chord(s: &str, modkey: Mods) -> Result<KeyEvent, ChordError> {
    let s = s.trim();
    if s.is_empty() {
        return Err(ChordError("empty key".into()));
    }
    // Allow a literal '+' key at the end: "mod++".
    let (mods_part, key_part) = if let Some(stripped) = s.strip_suffix("++") {
        (Some(stripped), "+")
    } else {
        match s.rfind('+') {
            Some(i) => (Some(&s[..i]), &s[i + 1..]),
            None => (None, s),
        }
    };
    let mut mods = Mods::NONE;
    if let Some(mp) = mods_part {
        for part in mp.split('+') {
            if part.eq_ignore_ascii_case("mod") {
                mods |= modkey;
            } else if let Some(m) = parse_mod(part) {
                mods |= m;
            } else {
                return Err(ChordError(format!("unknown modifier `{part}` in `{s}`")));
            }
        }
    }
    let key = parse_key_name(key_part)
        .ok_or_else(|| ChordError(format!("unknown key `{key_part}` in `{s}`")))?;
    Ok(KeyEvent::new(key, mods).canonical())
}

/// Human-readable chord, e.g. `alt+shift+h`.
pub fn display(ev: &KeyEvent) -> String {
    let mut out = String::new();
    for (m, name) in [
        (Mods::SUPER, "super"),
        (Mods::CTRL, "ctrl"),
        (Mods::ALT, "alt"),
        (Mods::SHIFT, "shift"),
    ] {
        if ev.mods.contains(m) {
            out.push_str(name);
            out.push('+');
        }
    }
    let key = match ev.key {
        Key::Char(' ') => "space".to_string(),
        Key::Char(c) => match unshifted_symbol(c) {
            Some(base) if !c.is_alphanumeric() && ev.mods.0 != 0 => {
                // Prefer "alt+shift+1" over "alt+!" in help text.
                out.push_str("shift+");
                base.to_string()
            }
            _ => c.to_string(),
        },
        Key::Enter => "Enter".into(),
        Key::Tab => "Tab".into(),
        Key::Backspace => "Backspace".into(),
        Key::Esc => "Esc".into(),
        Key::Up => "Up".into(),
        Key::Down => "Down".into(),
        Key::Left => "Left".into(),
        Key::Right => "Right".into(),
        Key::Home => "Home".into(),
        Key::End => "End".into(),
        Key::PageUp => "PageUp".into(),
        Key::PageDown => "PageDown".into(),
        Key::Insert => "Insert".into(),
        Key::Delete => "Delete".into(),
        Key::F(n) => format!("F{n}"),
    };
    out.push_str(&key);
    out
}

/// Encode a key for a program running in a PTY (xterm-style legacy encoding).
pub fn encode(ev: &KeyEvent, app_cursor: bool) -> Vec<u8> {
    let mods = ev.mods;
    let alt = mods.contains(Mods::ALT);
    let ctrl = mods.contains(Mods::CTRL);
    let shift = mods.contains(Mods::SHIFT);
    let param = mods.remove(Mods::SUPER).xterm_param();
    let mut out = Vec::new();

    let csi_mod = |out: &mut Vec<u8>, num: &str, fin: char| {
        if param > 1 {
            out.extend_from_slice(format!("\x1b[{};{}{}", if num.is_empty() { "1" } else { num }, param, fin).as_bytes());
        } else {
            out.extend_from_slice(format!("\x1b[{num}{fin}").as_bytes());
        }
    };

    match ev.key {
        Key::Char(c) => {
            if alt {
                out.push(0x1b);
            }
            let c = if shift && c.is_ascii_lowercase() { c.to_ascii_uppercase() } else { c };
            if ctrl {
                let b = match c.to_ascii_lowercase() {
                    l @ 'a'..='z' => Some(l as u8 & 0x1f),
                    ' ' | '2' | '@' => Some(0),
                    '[' | '3' => Some(0x1b),
                    '\\' | '4' => Some(0x1c),
                    ']' | '5' => Some(0x1d),
                    '^' | '6' => Some(0x1e),
                    '_' | '7' | '/' => Some(0x1f),
                    '?' | '8' => Some(0x7f),
                    _ => None,
                };
                if let Some(b) = b {
                    out.push(b);
                    return out;
                }
            }
            let mut buf = [0u8; 4];
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
        }
        Key::Enter => {
            if alt {
                out.push(0x1b);
            }
            out.push(b'\r');
        }
        Key::Tab => {
            if shift {
                out.extend_from_slice(b"\x1b[Z");
            } else {
                if alt {
                    out.push(0x1b);
                }
                out.push(b'\t');
            }
        }
        Key::Backspace => {
            if alt {
                out.push(0x1b);
            }
            out.push(if ctrl { 0x08 } else { 0x7f });
        }
        Key::Esc => {
            if alt {
                out.push(0x1b);
            }
            out.push(0x1b);
        }
        Key::Up | Key::Down | Key::Right | Key::Left | Key::Home | Key::End => {
            let fin = match ev.key {
                Key::Up => 'A',
                Key::Down => 'B',
                Key::Right => 'C',
                Key::Left => 'D',
                Key::Home => 'H',
                _ => 'F',
            };
            if param == 1 && app_cursor {
                out.extend_from_slice(format!("\x1bO{fin}").as_bytes());
            } else {
                csi_mod(&mut out, "", fin);
            }
        }
        Key::Insert => csi_mod(&mut out, "2", '~'),
        Key::Delete => csi_mod(&mut out, "3", '~'),
        Key::PageUp => csi_mod(&mut out, "5", '~'),
        Key::PageDown => csi_mod(&mut out, "6", '~'),
        Key::F(n @ 1..=4) => {
            let fin = (b'P' + n - 1) as char;
            if param == 1 {
                out.extend_from_slice(format!("\x1bO{fin}").as_bytes());
            } else {
                csi_mod(&mut out, "", fin);
            }
        }
        Key::F(n) => {
            let code = match n {
                5 => "15",
                6 => "17",
                7 => "18",
                8 => "19",
                9 => "20",
                10 => "21",
                11 => "23",
                _ => "24",
            };
            csi_mod(&mut out, code, '~');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mod_chords() {
        let ev = parse_chord("mod+shift+h", Mods::ALT).unwrap();
        assert_eq!(ev, KeyEvent::new(Key::Char('h'), Mods::ALT | Mods::SHIFT));
        let ev = parse_chord("mod+Enter", Mods::ALT).unwrap();
        assert_eq!(ev, KeyEvent::new(Key::Enter, Mods::ALT));
        let ev = parse_chord("ctrl+a", Mods::ALT).unwrap();
        assert_eq!(ev, KeyEvent::new(Key::Char('a'), Mods::CTRL));
    }

    #[test]
    fn shifted_digits_become_symbols() {
        let ev = parse_chord("mod+shift+1", Mods::ALT).unwrap();
        assert_eq!(ev, KeyEvent::new(Key::Char('!'), Mods::ALT));
        assert_eq!(display(&ev), "alt+shift+1");
    }

    #[test]
    fn plus_key_and_errors() {
        assert_eq!(parse_chord("mod++", Mods::ALT).unwrap().key, Key::Char('+'));
        assert!(parse_chord("hyper+x", Mods::ALT).is_err());
        assert!(parse_chord("mod+nope", Mods::ALT).is_err());
    }

    #[test]
    fn encodes_legacy_keys() {
        assert_eq!(encode(&KeyEvent::new(Key::Char('a'), Mods::CTRL), false), b"\x01");
        assert_eq!(encode(&KeyEvent::new(Key::Char('x'), Mods::ALT), false), b"\x1bx");
        assert_eq!(encode(&KeyEvent::new(Key::Char('h'), Mods::SHIFT), false), b"H");
        assert_eq!(encode(&KeyEvent::plain(Key::Up), true), b"\x1bOA");
        assert_eq!(encode(&KeyEvent::new(Key::Up, Mods::CTRL), true), b"\x1b[1;5A");
        assert_eq!(encode(&KeyEvent::new(Key::Delete, Mods::SHIFT), false), b"\x1b[3;2~");
        assert_eq!(encode(&KeyEvent::plain(Key::F(5)), false), b"\x1b[15~");
    }
}
