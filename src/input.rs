//! Parses raw bytes from the host terminal into input events.
//!
//! Handles legacy xterm keys, SS3, Alt-as-ESC-prefix, the kitty keyboard
//! protocol (`CSI … u`), SGR mouse, bracketed paste, focus reports and the
//! replies to the capability queries sent at startup.

use crate::keys::{Key, KeyEvent, Mods};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseKind {
    Press(MouseButton),
    Release(MouseButton),
    Drag(MouseButton),
    Move,
    ScrollUp,
    ScrollDown,
    ScrollLeft,
    ScrollRight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MouseEvent {
    pub kind: MouseKind,
    /// 0-based column.
    pub x: u16,
    /// 0-based row.
    pub y: u16,
    pub mods: Mods,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputEvent {
    Key(KeyEvent),
    Mouse(MouseEvent),
    Paste(Vec<u8>),
    Focus(bool),
    /// Reply to the DECRQM query for mode 2026.
    SyncOutput(bool),
    /// Reply to `CSI ? u`: the terminal speaks the kitty keyboard protocol.
    KittyKeyboard,
}

const PASTE_START: &[u8] = b"\x1b[200~";
const PASTE_END: &[u8] = b"\x1b[201~";

#[derive(Default)]
pub struct Parser {
    pending: Vec<u8>,
    paste: Option<Vec<u8>>,
}

enum Step {
    /// Consumed `n` bytes, maybe producing an event.
    Done(usize, Option<InputEvent>),
    /// Need more bytes to decide.
    Incomplete,
}

impl Parser {
    pub fn new() -> Parser {
        Parser::default()
    }

    /// True when bytes are held back waiting for the rest of a sequence.
    /// The caller should call `flush` after a short timeout.
    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty() && self.paste.is_none()
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Vec<InputEvent> {
        self.pending.extend_from_slice(bytes);
        let mut events = Vec::new();
        let mut i = 0;
        loop {
            if let Some(paste) = self.paste.as_mut() {
                let rest = &self.pending[i..];
                if let Some(pos) = find(rest, PASTE_END) {
                    paste.extend_from_slice(&rest[..pos]);
                    i += pos + PASTE_END.len();
                    events.push(InputEvent::Paste(self.paste.take().unwrap_or_default()));
                    continue;
                }
                // Keep a possible partial terminator in `pending`.
                let keep = partial_suffix(rest, PASTE_END);
                paste.extend_from_slice(&rest[..rest.len() - keep]);
                i = self.pending.len() - keep;
                break;
            }
            if i >= self.pending.len() {
                break;
            }
            match parse_one(&self.pending[i..], false) {
                Step::Done(n, ev) => {
                    if self.pending[i..].starts_with(PASTE_START) {
                        self.paste = Some(Vec::new());
                    } else if let Some(ev) = ev {
                        events.push(ev);
                    }
                    i += n;
                }
                Step::Incomplete => break,
            }
        }
        self.pending.drain(..i);
        events
    }

    /// Treat whatever is pending as complete (a lone ESC becomes the Esc key).
    pub fn flush(&mut self) -> Vec<InputEvent> {
        let mut events = Vec::new();
        let mut i = 0;
        while i < self.pending.len() && self.paste.is_none() {
            match parse_one(&self.pending[i..], true) {
                Step::Done(n, ev) => {
                    events.extend(ev);
                    i += n.max(1);
                }
                Step::Incomplete => i = self.pending.len(),
            }
        }
        if self.paste.is_none() {
            self.pending.clear();
        }
        events
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Length of the longest suffix of `hay` that is a proper prefix of `needle`.
fn partial_suffix(hay: &[u8], needle: &[u8]) -> usize {
    (1..needle.len().min(hay.len() + 1))
        .rev()
        .find(|&k| hay.ends_with(&needle[..k]))
        .unwrap_or(0)
}

fn key(k: Key, m: Mods) -> Option<InputEvent> {
    Some(InputEvent::Key(KeyEvent::new(k, m).canonical()))
}

/// Parse one event at the start of `b`. With `eof`, never return Incomplete
/// for a lone ESC.
fn parse_one(b: &[u8], eof: bool) -> Step {
    let c = b[0];
    if c == 0x1b {
        if b.len() == 1 {
            return if eof { Step::Done(1, key(Key::Esc, Mods::NONE)) } else { Step::Incomplete };
        }
        match b[1] {
            b'[' => return parse_csi(b, eof),
            b'O' => {
                if b.len() < 3 {
                    return if eof { Step::Done(2, key(Key::Char('o'), Mods::ALT | Mods::SHIFT)) } else { Step::Incomplete };
                }
                let k = match b[2] {
                    b'A' => Key::Up,
                    b'B' => Key::Down,
                    b'C' => Key::Right,
                    b'D' => Key::Left,
                    b'H' => Key::Home,
                    b'F' => Key::End,
                    b'P' => Key::F(1),
                    b'Q' => Key::F(2),
                    b'R' => Key::F(3),
                    b'S' => Key::F(4),
                    b'M' => Key::Enter,
                    _ => return Step::Done(3, None),
                };
                return Step::Done(3, key(k, Mods::NONE));
            }
            0x1b => {
                // ESC ESC: Alt+Esc, or ESC followed by a sequence.
                if b.len() >= 3 && (b[2] == b'[' || b[2] == b'O') {
                    return Step::Done(1, key(Key::Esc, Mods::NONE));
                }
                return Step::Done(2, key(Key::Esc, Mods::ALT));
            }
            _ => {
                // Alt + the following key.
                return match parse_plain(&b[1..], eof) {
                    Step::Done(n, Some(InputEvent::Key(mut k))) => {
                        k.mods |= Mods::ALT;
                        Step::Done(n + 1, Some(InputEvent::Key(k)))
                    }
                    Step::Done(n, other) => Step::Done(n + 1, other),
                    Step::Incomplete => Step::Incomplete,
                };
            }
        }
    }
    parse_plain(b, eof)
}

fn parse_plain(b: &[u8], eof: bool) -> Step {
    let c = b[0];
    let ev = match c {
        b'\r' | b'\n' => key(Key::Enter, Mods::NONE),
        b'\t' => key(Key::Tab, Mods::NONE),
        0x7f => key(Key::Backspace, Mods::NONE),
        0x00 => key(Key::Char(' '), Mods::CTRL),
        0x08 => key(Key::Char('h'), Mods::CTRL),
        0x01..=0x1a => key(Key::Char((c - 1 + b'a') as char), Mods::CTRL),
        0x1b => key(Key::Esc, Mods::NONE),
        0x1c => key(Key::Char('\\'), Mods::CTRL),
        0x1d => key(Key::Char(']'), Mods::CTRL),
        0x1e => key(Key::Char('^'), Mods::CTRL),
        0x1f => key(Key::Char('_'), Mods::CTRL),
        0x20..=0x7e => key(Key::Char(c as char), Mods::NONE),
        _ => {
            let len = utf8_len(c);
            if len == 0 {
                return Step::Done(1, None);
            }
            if b.len() < len {
                return if eof { Step::Done(b.len(), None) } else { Step::Incomplete };
            }
            return match std::str::from_utf8(&b[..len]).ok().and_then(|s| s.chars().next()) {
                Some(ch) => Step::Done(len, key(Key::Char(ch), Mods::NONE)),
                None => Step::Done(1, None),
            };
        }
    };
    Step::Done(1, ev)
}

fn utf8_len(first: u8) -> usize {
    match first {
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => 0,
    }
}

/// Parse `ESC [ …`.
fn parse_csi(b: &[u8], eof: bool) -> Step {
    // Find the final byte (0x40..=0x7e) after parameter/intermediate bytes.
    let mut end = None;
    for (j, &x) in b.iter().enumerate().skip(2) {
        if (0x40..=0x7e).contains(&x) {
            end = Some(j);
            break;
        }
        if !(0x20..=0x3f).contains(&x) {
            // Malformed: drop ESC [ and continue.
            return Step::Done(2, None);
        }
    }
    let Some(end) = end else {
        if eof && b.len() == 2 {
            // A lone `ESC [` that never completed is Alt+[ (copy mode by default).
            return Step::Done(2, key(Key::Char('['), Mods::ALT));
        }
        return if eof { Step::Done(b.len(), None) } else { Step::Incomplete };
    };
    let n = end + 1;
    let fin = b[end];
    let body = &b[2..end];
    let text = std::str::from_utf8(body).unwrap_or("");

    // Private / special prefixes.
    if let Some(rest) = text.strip_prefix('<') {
        return Step::Done(n, parse_sgr_mouse(rest, fin));
    }
    if let Some(rest) = text.strip_prefix('?') {
        if fin == b'u' {
            return Step::Done(n, Some(InputEvent::KittyKeyboard));
        }
        if fin == b'y' {
            // DECRPM: ? 2026 ; Ps $ y
            let rest = rest.trim_end_matches('$');
            let mut it = rest.split(';');
            if it.next() == Some("2026") {
                let ps: u8 = it.next().and_then(|p| p.parse().ok()).unwrap_or(0);
                return Step::Done(n, Some(InputEvent::SyncOutput(matches!(ps, 1..=3))));
            }
        }
        return Step::Done(n, None);
    }

    let params: Vec<&str> = text.split(';').collect();
    let num = |i: usize| -> u16 {
        params
            .get(i)
            .and_then(|p| p.split(':').next())
            .and_then(|p| p.parse().ok())
            .unwrap_or(0)
    };
    let mods = if params.len() >= 2 { Mods::from_xterm_param(num(1)) } else { Mods::NONE };

    let ev = match fin {
        b'A' => key(Key::Up, mods),
        b'B' => key(Key::Down, mods),
        b'C' => key(Key::Right, mods),
        b'D' => key(Key::Left, mods),
        b'H' => key(Key::Home, mods),
        b'F' => key(Key::End, mods),
        b'P' => key(Key::F(1), mods),
        b'Q' => key(Key::F(2), mods),
        b'R' => key(Key::F(3), mods),
        b'S' => key(Key::F(4), mods),
        b'Z' => key(Key::Tab, Mods::SHIFT | mods),
        b'I' if text.is_empty() => Some(InputEvent::Focus(true)),
        b'O' if text.is_empty() => Some(InputEvent::Focus(false)),
        b'~' => {
            let k = match num(0) {
                1 | 7 => Some(Key::Home),
                2 => Some(Key::Insert),
                3 => Some(Key::Delete),
                4 | 8 => Some(Key::End),
                5 => Some(Key::PageUp),
                6 => Some(Key::PageDown),
                11 => Some(Key::F(1)),
                12 => Some(Key::F(2)),
                13 => Some(Key::F(3)),
                14 => Some(Key::F(4)),
                15 => Some(Key::F(5)),
                17 => Some(Key::F(6)),
                18 => Some(Key::F(7)),
                19 => Some(Key::F(8)),
                20 => Some(Key::F(9)),
                21 => Some(Key::F(10)),
                23 => Some(Key::F(11)),
                24 => Some(Key::F(12)),
                // 200 is handled by the caller (paste start)
                _ => None,
            };
            k.and_then(|k| key(k, mods))
        }
        b'u' => parse_kitty(&params, mods),
        _ => None,
    };
    Step::Done(n, ev)
}

/// Kitty keyboard protocol: `CSI code[:alt…] ; mods[:event] [; text] u`.
fn parse_kitty(params: &[&str], mods: Mods) -> Option<InputEvent> {
    let code: u32 = params.first()?.split(':').next()?.parse().ok()?;
    // Event type 3 is a key release; we only act on press/repeat.
    if let Some(ev) = params.get(1).and_then(|p| p.split(':').nth(1))
        && ev == "3"
    {
        return None;
    }
    let k = match code {
        13 => Key::Enter,
        9 => Key::Tab,
        127 => Key::Backspace,
        27 => Key::Esc,
        57399..=57408 => Key::Char(char::from_digit(code - 57399, 10)?), // keypad digits
        57414 => Key::Enter,                                             // keypad enter
        57344..=63743 => return None,                                    // other private-use keys (modifiers, media…)
        _ => Key::Char(char::from_u32(code)?),
    };
    key(k, mods)
}

/// SGR mouse: `CSI < b ; x ; y (M|m)`.
fn parse_sgr_mouse(rest: &str, fin: u8) -> Option<InputEvent> {
    let mut it = rest.split(';');
    let b: u16 = it.next()?.parse().ok()?;
    let x: u16 = it.next()?.parse().ok()?;
    let y: u16 = it.next()?.parse().ok()?;
    let mut mods = Mods::NONE;
    if b & 4 != 0 {
        mods |= Mods::SHIFT;
    }
    if b & 8 != 0 {
        mods |= Mods::ALT;
    }
    if b & 16 != 0 {
        mods |= Mods::CTRL;
    }
    let button = match b & 3 {
        0 => Some(MouseButton::Left),
        1 => Some(MouseButton::Middle),
        2 => Some(MouseButton::Right),
        _ => None,
    };
    let kind = if b & 64 != 0 {
        match b & 3 {
            0 => MouseKind::ScrollUp,
            1 => MouseKind::ScrollDown,
            2 => MouseKind::ScrollLeft,
            _ => MouseKind::ScrollRight,
        }
    } else if b & 32 != 0 {
        match button {
            Some(btn) => MouseKind::Drag(btn),
            None => MouseKind::Move,
        }
    } else if fin == b'm' {
        MouseKind::Release(button.unwrap_or(MouseButton::Left))
    } else {
        MouseKind::Press(button?)
    };
    Some(InputEvent::Mouse(MouseEvent {
        kind,
        x: x.saturating_sub(1),
        y: y.saturating_sub(1),
        mods,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(key: Key, mods: Mods) -> InputEvent {
        InputEvent::Key(KeyEvent::new(key, mods))
    }

    #[test]
    fn plain_and_alt_keys() {
        let mut p = Parser::new();
        assert_eq!(p.feed(b"a"), vec![k(Key::Char('a'), Mods::NONE)]);
        assert_eq!(p.feed(b"\x1bh"), vec![k(Key::Char('h'), Mods::ALT)]);
        assert_eq!(p.feed(b"\x1bH"), vec![k(Key::Char('h'), Mods::ALT | Mods::SHIFT)]);
        assert_eq!(p.feed(b"\x1b\x08"), vec![k(Key::Char('h'), Mods::ALT | Mods::CTRL)]);
        assert_eq!(p.feed(b"\x1b\r"), vec![k(Key::Enter, Mods::ALT)]);
        assert_eq!(p.feed(b"\x1b!"), vec![k(Key::Char('!'), Mods::ALT)]);
    }

    #[test]
    fn lone_escape_waits_for_flush() {
        let mut p = Parser::new();
        assert!(p.feed(b"\x1b").is_empty());
        assert!(p.has_pending());
        assert_eq!(p.flush(), vec![k(Key::Esc, Mods::NONE)]);
        assert!(!p.has_pending());
        assert!(p.feed(b"\x1b[").is_empty());
        assert_eq!(p.flush(), vec![k(Key::Char('['), Mods::ALT)]);
    }

    #[test]
    fn split_sequences_are_joined() {
        let mut p = Parser::new();
        assert!(p.feed(b"\x1b[1;").is_empty());
        assert_eq!(p.feed(b"5A"), vec![k(Key::Up, Mods::CTRL)]);
        assert!(p.feed(&"é".as_bytes()[..1]).is_empty());
        assert_eq!(p.feed(&"é".as_bytes()[1..]), vec![k(Key::Char('é'), Mods::NONE)]);
    }

    #[test]
    fn kitty_keys() {
        let mut p = Parser::new();
        assert_eq!(p.feed(b"\x1b[104;3u"), vec![k(Key::Char('h'), Mods::ALT)]);
        assert_eq!(p.feed(b"\x1b[49;4u"), vec![k(Key::Char('!'), Mods::ALT)]);
        assert_eq!(p.feed(b"\x1b[13;3u"), vec![k(Key::Enter, Mods::ALT)]);
        assert_eq!(p.feed(b"\x1b[104;3:3u"), vec![]);
        assert_eq!(p.feed(b"\x1b[?1u"), vec![InputEvent::KittyKeyboard]);
    }

    #[test]
    fn sgr_mouse() {
        let mut p = Parser::new();
        let ev = p.feed(b"\x1b[<0;10;5M");
        assert_eq!(
            ev,
            vec![InputEvent::Mouse(MouseEvent { kind: MouseKind::Press(MouseButton::Left), x: 9, y: 4, mods: Mods::NONE })]
        );
        let ev = p.feed(b"\x1b[<32;11;5M\x1b[<0;11;5m\x1b[<65;1;1M");
        assert!(matches!(ev[0], InputEvent::Mouse(MouseEvent { kind: MouseKind::Drag(MouseButton::Left), .. })));
        assert!(matches!(ev[1], InputEvent::Mouse(MouseEvent { kind: MouseKind::Release(_), .. })));
        assert!(matches!(ev[2], InputEvent::Mouse(MouseEvent { kind: MouseKind::ScrollDown, .. })));
    }

    #[test]
    fn bracketed_paste_across_reads() {
        let mut p = Parser::new();
        assert!(p.feed(b"\x1b[200~hel").is_empty());
        assert!(p.feed(b"lo\x1b[20").is_empty());
        assert_eq!(p.feed(b"1~x"), vec![InputEvent::Paste(b"hello".to_vec()), k(Key::Char('x'), Mods::NONE)]);
    }

    #[test]
    fn capability_replies_and_focus() {
        let mut p = Parser::new();
        assert_eq!(p.feed(b"\x1b[?2026;2$y"), vec![InputEvent::SyncOutput(true)]);
        assert_eq!(p.feed(b"\x1b[?2026;0$y"), vec![InputEvent::SyncOutput(false)]);
        assert_eq!(p.feed(b"\x1b[I\x1b[O"), vec![InputEvent::Focus(true), InputEvent::Focus(false)]);
    }
}
