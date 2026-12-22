//! The command language shared by keybindings, the palette and `termnl msg`.
//!
//! A command is one line: a name followed by arguments, e.g. `focus left`,
//! `resize right 5`, `workspace 3`, `new-pane htop`, `exec notify-send hi`.

use crate::layout::{Direction, LayoutKind};

#[derive(Clone, Debug, PartialEq)]
pub enum LayoutArg {
    Set(LayoutKind),
    Next,
    Prev,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Open a pane next to the focused one; optional split direction and program.
    NewPane { split: Option<crate::layout::SplitHint>, cmd: Option<String> },
    /// Open a floating pane.
    NewFloat { cmd: Option<String> },
    Close,
    Focus(Direction),
    FocusCycle(i32),
    /// Focus a pane by id, switching workspace if needed.
    FocusPane(u32),
    /// Swap the focused pane with its neighbor (or nudge a floating pane).
    Move(Direction),
    Resize(Direction, i32),
    Fullscreen,
    ToggleFloat,
    Layout(LayoutArg),
    Balance,
    MasterCount(i32),
    Workspace(usize),
    WorkspaceCycle(i32),
    /// Send the focused pane to a workspace (stay here).
    SendTo(usize),
    /// Send the focused pane to a workspace and follow it.
    MoveTo(usize),
    Scratchpad,
    Palette,
    CopyMode,
    Search,
    Scroll(i32),
    ScrollPage(i32),
    Detach,
    /// Run a shell command in the background.
    Exec(String),
    /// Type text into the focused pane (escapes like `\n` allowed).
    SendKeys(String),
    Mode(ModeArg),
    Rename(String),
    /// Switch theme for this session (until the next config reload).
    Theme(String),
    Reload,
    Quit,
    // Queries (useful from `termnl msg`).
    ListPanes,
    ListWorkspaces,
    Capture,
    Version,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModeArg {
    Normal,
    Command,
    Toggle,
}

/// Name, arguments and description for every command (palette and help).
pub const COMMANDS: &[(&str, &str, &str)] = &[
    ("new-pane", "[h|v] [program…]", "Open a pane next to the focused one"),
    ("new-float", "[program…]", "Open a floating pane"),
    ("close", "", "Close the focused pane"),
    ("focus", "left|right|up|down|next|prev", "Move focus"),
    ("focus-pane", "ID", "Focus a pane by id (see list-panes)"),
    ("move", "left|right|up|down", "Swap the focused pane with its neighbor"),
    ("resize", "left|right|up|down [cells]", "Move the nearest border"),
    ("fullscreen", "", "Toggle fullscreen for the focused pane"),
    ("float", "", "Toggle floating for the focused pane"),
    ("layout", "next|prev|dwindle|master-stack|grid|monocle|floating", "Change the workspace layout"),
    ("balance", "", "Reset split sizes"),
    ("master", "inc|dec", "Change the number of master panes"),
    ("workspace", "N|next|prev", "Switch workspace"),
    ("send", "N", "Send the focused pane to workspace N"),
    ("move-to", "N", "Send the focused pane to workspace N and follow it"),
    ("scratchpad", "", "Show or hide the scratchpad"),
    ("palette", "", "Open the command palette"),
    ("copy-mode", "", "Enter copy mode on the focused pane"),
    ("search", "", "Search the focused pane's scrollback"),
    ("scroll", "up|down [lines] | page-up|page-down", "Scroll the focused pane"),
    ("detach", "", "Detach from the session (it keeps running)"),
    ("exec", "command…", "Run a shell command in the background"),
    ("send-keys", "text", "Type text into the focused pane"),
    ("mode", "normal|command|toggle", "Switch input mode (modal input)"),
    ("rename", "name", "Rename the current workspace"),
    ("theme", "name", "Switch theme for this session"),
    ("reload", "", "Reload the config file"),
    ("quit", "", "End the session and close every pane"),
    ("list-panes", "", "Print panes (for termnl msg)"),
    ("list-workspaces", "", "Print workspaces (for termnl msg)"),
    ("capture", "", "Print the focused pane's screen (for termnl msg)"),
    ("version", "", "Print the termnl version"),
];

fn workspace_num(s: Option<&str>) -> Result<usize, String> {
    let s = s.ok_or("needs a workspace number")?;
    match s.parse::<usize>() {
        Ok(n) if n >= 1 => Ok(n),
        _ => Err(format!("`{s}` is not a workspace number (1, 2, …)")),
    }
}

impl Command {
    pub fn parse(line: &str) -> Result<Command, String> {
        let line = line.trim();
        let (name, rest) = match line.split_once(char::is_whitespace) {
            Some((n, r)) => (n, r.trim()),
            None => (line, ""),
        };
        let mut args = rest.split_whitespace();
        let a0 = args.next();
        let a1 = args.next();
        let rest_opt = (!rest.is_empty()).then(|| rest.to_string());
        let dir = |s: Option<&str>| -> Result<Direction, String> {
            let s = s.ok_or("needs a direction: left, right, up or down")?;
            Direction::parse(s).ok_or_else(|| format!("`{s}` is not a direction (left, right, up, down)"))
        };
        let cmd = match name {
            "new-pane" | "new" | "split" | "spawn" => {
                use crate::layout::SplitHint;
                let (split, cmd) = match a0 {
                    Some("h" | "horizontal" | "right") => (Some(SplitHint::Horizontal), rest.split_once(' ').map(|x| x.1.trim().to_string())),
                    Some("v" | "vertical" | "down") => (Some(SplitHint::Vertical), rest.split_once(' ').map(|x| x.1.trim().to_string())),
                    _ => (None, rest_opt),
                };
                Command::NewPane { split, cmd: cmd.filter(|c| !c.is_empty()) }
            }
            "new-float" => Command::NewFloat { cmd: rest_opt },
            "close" | "kill-pane" => Command::Close,
            "focus" => match a0 {
                Some("next") => Command::FocusCycle(1),
                Some("prev" | "previous") => Command::FocusCycle(-1),
                other => Command::Focus(dir(other)?),
            },
            "focus-pane" => {
                let s = a0.ok_or("focus-pane needs a pane id")?;
                Command::FocusPane(s.parse().map_err(|_| format!("`{s}` is not a pane id"))?)
            }
            "move" | "swap" => Command::Move(dir(a0)?),
            "resize" => {
                let d = dir(a0)?;
                let n = match a1 {
                    Some(s) => s.parse::<i32>().map_err(|_| format!("`{s}` is not a number of cells"))?,
                    None => 2,
                };
                Command::Resize(d, n)
            }
            "fullscreen" | "zoom" => Command::Fullscreen,
            "float" | "toggle-float" | "toggle-floating" => Command::ToggleFloat,
            "layout" => match a0 {
                Some("next") | None => Command::Layout(LayoutArg::Next),
                Some("prev" | "previous") => Command::Layout(LayoutArg::Prev),
                Some(k) => Command::Layout(LayoutArg::Set(
                    LayoutKind::parse(k).ok_or_else(|| format!("unknown layout `{k}` (dwindle, master-stack, grid, monocle, floating)"))?,
                )),
            },
            "balance" | "equalize" => Command::Balance,
            "master" => match a0 {
                Some("inc" | "+") => Command::MasterCount(1),
                Some("dec" | "-") => Command::MasterCount(-1),
                _ => return Err("master needs `inc` or `dec`".into()),
            },
            "workspace" | "ws" => match a0 {
                Some("next") => Command::WorkspaceCycle(1),
                Some("prev" | "previous") => Command::WorkspaceCycle(-1),
                other => Command::Workspace(workspace_num(other)?),
            },
            "send" | "send-to" | "move-to-workspace-silent" => Command::SendTo(workspace_num(a0)?),
            "move-to" | "move-to-workspace" => Command::MoveTo(workspace_num(a0)?),
            "scratchpad" => Command::Scratchpad,
            "palette" => Command::Palette,
            "copy-mode" | "copy" => Command::CopyMode,
            "search" => Command::Search,
            "scroll" => match a0 {
                Some("page-up") => Command::ScrollPage(1),
                Some("page-down") => Command::ScrollPage(-1),
                Some("up") | Some("down") => {
                    let n: i32 = a1.and_then(|s| s.parse().ok()).unwrap_or(3);
                    Command::Scroll(if a0 == Some("up") { n } else { -n })
                }
                _ => return Err("scroll needs up, down, page-up or page-down".into()),
            },
            "detach" => Command::Detach,
            "exec" => Command::Exec(rest_opt.ok_or("exec needs a command")?),
            "send-keys" | "type" => Command::SendKeys(rest_opt.ok_or("send-keys needs text")?),
            "mode" => match a0 {
                Some("normal") => Command::Mode(ModeArg::Normal),
                Some("command") => Command::Mode(ModeArg::Command),
                Some("toggle") | None => Command::Mode(ModeArg::Toggle),
                Some(m) => return Err(format!("unknown mode `{m}` (normal, command, toggle)")),
            },
            "rename" | "rename-workspace" => Command::Rename(rest_opt.ok_or("rename needs a name")?),
            "theme" => Command::Theme(a0.ok_or("theme needs a name")?.to_string()),
            "reload" | "reload-config" => Command::Reload,
            "quit" | "kill-session" | "exit" => Command::Quit,
            "list-panes" | "panes" => Command::ListPanes,
            "list-workspaces" | "workspaces" => Command::ListWorkspaces,
            "capture" | "capture-pane" => Command::Capture,
            "version" => Command::Version,
            "" => return Err("empty command".into()),
            other => return Err(format!("unknown command `{other}`")),
        };
        Ok(cmd)
    }
}

/// Unescape `\n`, `\r`, `\t`, `\e`, `\\` and `\xNN` for `send-keys`.
pub fn unescape(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            let mut buf = [0u8; 4];
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            continue;
        }
        match chars.next() {
            Some('n') => out.push(b'\n'),
            Some('r') => out.push(b'\r'),
            Some('t') => out.push(b'\t'),
            Some('e') => out.push(0x1b),
            Some('\\') => out.push(b'\\'),
            Some('x') => {
                let hex: String = chars.by_ref().take(2).collect();
                if let Ok(b) = u8::from_str_radix(&hex, 16) {
                    out.push(b);
                }
            }
            Some(other) => {
                out.push(b'\\');
                let mut buf = [0u8; 4];
                out.extend_from_slice(other.encode_utf8(&mut buf).as_bytes());
            }
            None => out.push(b'\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::SplitHint;

    #[test]
    fn parses_common_commands() {
        assert_eq!(Command::parse("focus left"), Ok(Command::Focus(Direction::Left)));
        assert_eq!(Command::parse("resize right 5"), Ok(Command::Resize(Direction::Right, 5)));
        assert_eq!(Command::parse("resize up"), Ok(Command::Resize(Direction::Up, 2)));
        assert_eq!(Command::parse("workspace 3"), Ok(Command::Workspace(3)));
        assert_eq!(Command::parse("layout grid"), Ok(Command::Layout(LayoutArg::Set(LayoutKind::Grid))));
        assert_eq!(Command::parse("new-pane"), Ok(Command::NewPane { split: None, cmd: None }));
        assert_eq!(Command::parse("new-pane htop -d 5"), Ok(Command::NewPane { split: None, cmd: Some("htop -d 5".into()) }));
        assert_eq!(Command::parse("split v htop"), Ok(Command::NewPane { split: Some(SplitHint::Vertical), cmd: Some("htop".into()) }));
        assert_eq!(Command::parse("exec notify-send 'hi there'"), Ok(Command::Exec("notify-send 'hi there'".into())));
    }

    #[test]
    fn rejects_bad_input_clearly() {
        assert_eq!(Command::parse("focus sideways"), Err("`sideways` is not a direction (left, right, up, down)".into()));
        assert_eq!(Command::parse("workspace 0"), Err("`0` is not a workspace number (1, 2, …)".into()));
        assert_eq!(Command::parse("frobnicate"), Err("unknown command `frobnicate`".into()));
        assert!(Command::parse("layout spiral").is_err());
    }

    #[test]
    fn every_listed_command_parses() {
        for (name, args, _) in COMMANDS {
            let sample = match *name {
                "focus" | "move" | "resize" => format!("{name} left"),
                "layout" => format!("{name} next"),
                "master" => format!("{name} inc"),
                "workspace" | "send" | "move-to" => format!("{name} 2"),
                "scroll" => format!("{name} up"),
                "exec" | "send-keys" | "rename" | "theme" => format!("{name} x"),
                "focus-pane" => format!("{name} 1"),
                "mode" => format!("{name} toggle"),
                _ => name.to_string(),
            };
            assert!(Command::parse(&sample).is_ok(), "{sample} ({args})");
        }
    }

    #[test]
    fn unescapes_send_keys() {
        assert_eq!(unescape(r"ls\n"), b"ls\n");
        assert_eq!(unescape(r"\e[A\x41"), b"\x1b[AA");
    }
}
