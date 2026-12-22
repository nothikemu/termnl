//! Keybindings: a trie of chord sequences mapped to commands.
//!
//! A binding is one or more chords separated by spaces: `"mod+Enter"`,
//! `"mod+g s"`, `"leader c"`. `leader` stands for `input.leader`.

use std::collections::{BTreeMap, HashMap};

use crate::command::Command;
use crate::config::DEFAULT_BINDS;
use crate::keys::{self, KeyEvent, Mods};

/// Parse `input.modifier`: `alt`, `ctrl`, `super`, or a combination like `ctrl+alt`.
pub fn parse_modifier(s: &str) -> Result<Mods, String> {
    let mut mods = Mods::NONE;
    for part in s.split('+') {
        if part.eq_ignore_ascii_case("shift") {
            return Err("shift can't be the modifier (it would swallow capital letters)".into());
        }
        mods |= keys::parse_mod(part.trim()).ok_or_else(|| format!("unknown modifier `{part}` (alt, ctrl, super)"))?;
    }
    if mods.is_empty() {
        return Err("the modifier can't be empty".into());
    }
    Ok(mods)
}

/// Parse a space-separated chord sequence.
pub fn parse_sequence(s: &str, modkey: Mods, leader: Option<KeyEvent>) -> Result<Vec<KeyEvent>, String> {
    let mut seq = Vec::new();
    for tok in s.split_whitespace() {
        if tok.eq_ignore_ascii_case("leader") {
            seq.push(leader.ok_or("uses `leader` but input.leader is not set")?);
        } else {
            seq.push(keys::parse_chord(tok, modkey).map_err(|e| e.0)?);
        }
    }
    if seq.is_empty() {
        return Err("empty key sequence".into());
    }
    Ok(seq)
}

#[derive(Default, Debug)]
struct Node {
    command: Option<Command>,
    children: HashMap<KeyEvent, Node>,
}

/// The result of feeding one key.
#[derive(Debug, PartialEq)]
pub enum Feed {
    /// A binding matched.
    Run(Command),
    /// A prefix matched; wait for more keys (or the timeout).
    Pending,
    /// No binding: these keys go to the focused program.
    Forward(Vec<KeyEvent>),
    /// No binding, but the keys are swallowed (failed leader sequence).
    Drop,
}

#[derive(Default, Debug)]
pub struct Keymap {
    root: Node,
    leader: Option<KeyEvent>,
    buffer: Vec<KeyEvent>,
}

impl Keymap {
    /// Build from defaults (optional) plus user bindings; `"none"` unbinds.
    pub fn build(
        user: &BTreeMap<String, String>,
        include_defaults: bool,
        modkey: Mods,
        leader: Option<KeyEvent>,
    ) -> Result<Keymap, String> {
        let mut table: Vec<(Vec<KeyEvent>, Option<Command>)> = Vec::new();
        if include_defaults {
            for (k, c) in DEFAULT_BINDS {
                let seq = parse_sequence(k, modkey, leader)?;
                table.push((seq, Some(Command::parse(c)?)));
            }
        }
        for (k, c) in user {
            let seq = parse_sequence(k, modkey, leader).map_err(|e| format!("binding \"{k}\": {e}"))?;
            let cmd = if c == "none" { None } else { Some(Command::parse(c).map_err(|e| format!("binding \"{k}\": {e}"))?) };
            table.retain(|(s, _)| *s != seq);
            table.push((seq, cmd));
        }
        let mut km = Keymap { leader, ..Keymap::default() };
        for (seq, cmd) in table {
            if let Some(cmd) = cmd {
                km.insert(&seq, cmd);
            }
        }
        Ok(km)
    }

    /// Bindings for command mode: `command_binds` plus every binding whose
    /// chords use the modifier, with the modifier removed.
    pub fn build_command_mode(
        user: &BTreeMap<String, String>,
        command_binds: &BTreeMap<String, String>,
        include_defaults: bool,
        modkey: Mods,
    ) -> Result<Keymap, String> {
        let full = Keymap::build(user, include_defaults, modkey, None).or_else(|_| {
            // Leader bindings can't be stripped; build without them.
            let filtered: BTreeMap<String, String> =
                user.iter().filter(|(k, _)| !k.contains("leader")).map(|(k, v)| (k.clone(), v.clone())).collect();
            Keymap::build(&filtered, include_defaults, modkey, None)
        })?;
        let mut km = Keymap::default();
        for (seq, cmd) in full.bindings() {
            if seq.iter().all(|k| k.mods.contains(modkey)) {
                let stripped: Vec<KeyEvent> = seq.iter().map(|k| KeyEvent::new(k.key, k.mods.remove(modkey)).canonical()).collect();
                km.insert(&stripped, cmd);
            }
        }
        for (k, c) in command_binds {
            let seq = parse_sequence(k, modkey, None)?;
            if c == "none" {
                km.remove(&seq);
            } else {
                km.insert(&seq, Command::parse(c)?);
            }
        }
        Ok(km)
    }

    fn insert(&mut self, seq: &[KeyEvent], cmd: Command) {
        let mut node = &mut self.root;
        for k in seq {
            node = node.children.entry(*k).or_default();
        }
        node.command = Some(cmd);
    }

    fn remove(&mut self, seq: &[KeyEvent]) {
        let mut node = &mut self.root;
        for k in seq {
            match node.children.get_mut(k) {
                Some(n) => node = n,
                None => return,
            }
        }
        node.command = None;
    }

    /// Every binding as (sequence, command), for the palette and help.
    pub fn bindings(&self) -> Vec<(Vec<KeyEvent>, Command)> {
        fn walk(n: &Node, prefix: &mut Vec<KeyEvent>, out: &mut Vec<(Vec<KeyEvent>, Command)>) {
            if let Some(c) = &n.command {
                out.push((prefix.clone(), c.clone()));
            }
            for (k, child) in &n.children {
                prefix.push(*k);
                walk(child, prefix, out);
                prefix.pop();
            }
        }
        let mut out = Vec::new();
        walk(&self.root, &mut Vec::new(), &mut out);
        out
    }

    /// Display string of the first binding that runs `cmd`, if any.
    pub fn key_for(&self, cmd: &Command) -> Option<String> {
        let mut found: Vec<String> = self
            .bindings()
            .into_iter()
            .filter(|(_, c)| c == cmd)
            .map(|(seq, _)| seq.iter().map(keys::display).collect::<Vec<_>>().join(" "))
            .collect();
        found.sort_by_key(|s| (s.len(), s.clone()));
        found.into_iter().next()
    }

    pub fn is_pending(&self) -> bool {
        !self.buffer.is_empty()
    }

    pub fn reset(&mut self) {
        self.buffer.clear();
    }

    /// Feed one key.
    pub fn feed(&mut self, key: KeyEvent) -> Feed {
        // Leader twice sends the leader key itself to the program.
        if self.buffer.len() == 1 && Some(self.buffer[0]) == self.leader && Some(key) == self.leader {
            self.buffer.clear();
            return Feed::Forward(vec![key]);
        }
        self.buffer.push(key);
        let mut node = &self.root;
        for k in &self.buffer {
            match node.children.get(k) {
                Some(n) => node = n,
                None => {
                    let keys = std::mem::take(&mut self.buffer);
                    return if self.leader.is_some() && keys.first() == self.leader.as_ref() {
                        Feed::Drop
                    } else {
                        Feed::Forward(keys)
                    };
                }
            }
        }
        if node.children.is_empty() {
            self.buffer.clear();
            return match &node.command {
                Some(c) => Feed::Run(c.clone()),
                None => Feed::Drop,
            };
        }
        Feed::Pending
    }

    /// The sequence timed out: run the prefix's own command if it has one,
    /// otherwise forward (or drop) the buffered keys.
    pub fn timeout(&mut self) -> Feed {
        if self.buffer.is_empty() {
            return Feed::Drop;
        }
        let keys = std::mem::take(&mut self.buffer);
        let mut node = &self.root;
        for k in &keys {
            match node.children.get(k) {
                Some(n) => node = n,
                None => return Feed::Forward(keys),
            }
        }
        if let Some(c) = &node.command {
            return Feed::Run(c.clone());
        }
        if self.leader.is_some() && keys.first() == self.leader.as_ref() { Feed::Drop } else { Feed::Forward(keys) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::Key;
    use crate::layout::Direction;

    fn k(c: char, mods: Mods) -> KeyEvent {
        KeyEvent::new(Key::Char(c), mods)
    }

    fn user(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn defaults_cover_the_documented_keys() {
        let mut km = Keymap::build(&BTreeMap::new(), true, Mods::ALT, None).unwrap();
        assert_eq!(km.feed(KeyEvent::new(Key::Enter, Mods::ALT)), Feed::Run(Command::parse("new-pane").unwrap()));
        assert_eq!(km.feed(k('q', Mods::ALT)), Feed::Run(Command::Close));
        assert_eq!(km.feed(k('h', Mods::ALT)), Feed::Run(Command::Focus(Direction::Left)));
        assert_eq!(km.feed(k('l', Mods::ALT | Mods::SHIFT)), Feed::Run(Command::Move(Direction::Right)));
        assert_eq!(km.feed(k('k', Mods::ALT | Mods::CTRL)), Feed::Run(Command::Resize(Direction::Up, 1)));
        assert_eq!(km.feed(k('3', Mods::ALT)), Feed::Run(Command::Workspace(3)));
        assert_eq!(km.feed(k('#', Mods::ALT)), Feed::Run(Command::SendTo(3)));
        assert_eq!(km.feed(k('f', Mods::ALT)), Feed::Run(Command::Fullscreen));
        assert_eq!(km.feed(k('v', Mods::ALT)), Feed::Run(Command::ToggleFloat));
        assert_eq!(km.feed(k(' ', Mods::ALT)), Feed::Run(Command::parse("layout next").unwrap()));
        assert_eq!(km.feed(k('p', Mods::ALT)), Feed::Run(Command::Palette));
        assert_eq!(km.feed(k('[', Mods::ALT)), Feed::Run(Command::CopyMode));
        assert_eq!(km.feed(k('d', Mods::ALT)), Feed::Run(Command::Detach));
        // Unbound keys pass through.
        assert_eq!(km.feed(k('x', Mods::NONE)), Feed::Forward(vec![k('x', Mods::NONE)]));
    }

    #[test]
    fn user_bindings_override_and_unbind() {
        let mut km = Keymap::build(&user(&[("mod+q", "none"), ("mod+t", "new-float")]), true, Mods::ALT, None).unwrap();
        assert_eq!(km.feed(k('q', Mods::ALT)), Feed::Forward(vec![k('q', Mods::ALT)]));
        assert_eq!(km.feed(k('t', Mods::ALT)), Feed::Run(Command::NewFloat { cmd: None }));
        let km = Keymap::build(&user(&[("mod+t", "close")]), false, Mods::ALT, None).unwrap();
        assert_eq!(km.bindings().len(), 1);
    }

    #[test]
    fn sequences_and_timeouts() {
        let mut km = Keymap::build(&user(&[("mod+g s", "exec git status"), ("mod+g", "fullscreen")]), false, Mods::ALT, None).unwrap();
        assert_eq!(km.feed(k('g', Mods::ALT)), Feed::Pending);
        assert_eq!(km.feed(k('s', Mods::NONE)), Feed::Run(Command::Exec("git status".into())));
        // Prefix with its own command runs on timeout.
        assert_eq!(km.feed(k('g', Mods::ALT)), Feed::Pending);
        assert_eq!(km.timeout(), Feed::Run(Command::Fullscreen));
        // A wrong second key forwards both keys.
        assert_eq!(km.feed(k('g', Mods::ALT)), Feed::Pending);
        assert_eq!(km.feed(k('x', Mods::NONE)), Feed::Forward(vec![k('g', Mods::ALT), k('x', Mods::NONE)]));
    }

    #[test]
    fn leader_sequences() {
        let leader = k('a', Mods::CTRL);
        let mut km = Keymap::build(&user(&[("leader c", "new-pane"), ("leader shift+5", "new-pane h")]), false, Mods::ALT, Some(leader)).unwrap();
        assert_eq!(km.feed(leader), Feed::Pending);
        assert_eq!(km.feed(k('c', Mods::NONE)), Feed::Run(Command::NewPane { split: None, cmd: None }));
        assert_eq!(km.feed(leader), Feed::Pending);
        assert_eq!(km.feed(k('%', Mods::NONE)), Feed::Run(Command::parse("new-pane h").unwrap()));
        // Unknown key after the leader is swallowed; leader twice sends it through.
        assert_eq!(km.feed(leader), Feed::Pending);
        assert_eq!(km.feed(k('z', Mods::NONE)), Feed::Drop);
        assert_eq!(km.feed(leader), Feed::Pending);
        assert_eq!(km.feed(leader), Feed::Forward(vec![leader]));
        assert!(parse_sequence("leader c", Mods::ALT, None).is_err());
    }

    #[test]
    fn command_mode_strips_the_modifier() {
        let mut km = Keymap::build_command_mode(&BTreeMap::new(), &user(&[("n", "new-pane")]), true, Mods::ALT).unwrap();
        assert_eq!(km.feed(k('h', Mods::NONE)), Feed::Run(Command::Focus(Direction::Left)));
        assert_eq!(km.feed(k('h', Mods::SHIFT)), Feed::Run(Command::Move(Direction::Left)));
        assert_eq!(km.feed(k('2', Mods::NONE)), Feed::Run(Command::Workspace(2)));
        assert_eq!(km.feed(k('@', Mods::NONE)), Feed::Run(Command::SendTo(2)));
        assert_eq!(km.feed(k('n', Mods::NONE)), Feed::Run(Command::NewPane { split: None, cmd: None }));
    }

    #[test]
    fn modifier_parsing() {
        assert_eq!(parse_modifier("alt"), Ok(Mods::ALT));
        assert_eq!(parse_modifier("ctrl+alt"), Ok(Mods::CTRL | Mods::ALT));
        assert!(parse_modifier("shift").is_err());
        assert!(parse_modifier("hyper").is_err());
    }

    #[test]
    fn key_for_finds_shortest() {
        let km = Keymap::build(&BTreeMap::new(), true, Mods::ALT, None).unwrap();
        assert_eq!(km.key_for(&Command::Palette).as_deref(), Some("alt+p"));
        assert_eq!(km.key_for(&Command::SendTo(1)).as_deref(), Some("alt+shift+1"));
    }
}
