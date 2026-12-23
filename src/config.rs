//! Configuration: `~/.config/termnl/config.toml`.
//!
//! Every field has a default, so an empty file (or no file) is valid. The
//! commented default config printed by `--print-default-config` lives in
//! `default_config.toml`; a test checks it parses to `Config::default()`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

pub const DEFAULT_CONFIG: &str = include_str!("default_config.toml");

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Theme name: a built-in or a file in `~/.config/termnl/themes/<name>.toml`.
    pub theme: String,
    pub general: General,
    pub input: Input,
    pub appearance: Appearance,
    /// Per-color overrides on top of the theme.
    pub colors: BTreeMap<String, String>,
    pub layout: LayoutCfg,
    pub bar: Bar,
    pub animations: Animations,
    pub mouse: Mouse,
    pub workspaces: Workspaces,
    #[serde(rename = "workspace")]
    pub workspace_rules: Vec<WorkspaceRule>,
    #[serde(rename = "rule")]
    pub rules: Vec<WindowRule>,
    pub scratchpad: Scratchpad,
    /// Chord(s) → command. `"none"` removes a default binding.
    pub binds: BTreeMap<String, String>,
    /// Bare keys used in command mode when `input.modal = true`.
    pub command_binds: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct General {
    /// Shell for new panes; empty means `$SHELL`, then `/bin/sh`.
    pub shell: String,
    /// Lines of scrollback per pane.
    pub scrollback: usize,
    /// Upper bound on frames per second.
    pub fps: u32,
    /// New panes start in the focused pane's working directory.
    pub inherit_cwd: bool,
    /// End the session when the last pane closes.
    pub exit_when_empty: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Input {
    /// What `mod` means in bindings: alt, ctrl, super, or a combo like `ctrl+alt`.
    pub modifier: String,
    /// Optional leader chord, used as `leader` in bindings (e.g. "ctrl+a").
    pub leader: String,
    /// How long to wait for the next key of a multi-key binding.
    pub sequence_timeout_ms: u64,
    /// Start in normal (pass-through) mode and use a key to enter command mode.
    pub modal: bool,
    /// Toggles command mode when `modal = true`.
    pub command_mode_key: String,
    /// Use the kitty keyboard protocol when the terminal supports it.
    pub kitty_keyboard: bool,
    /// Keep the built-in bindings (set false to start from an empty table).
    pub default_binds: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Appearance {
    pub gaps_in: u16,
    pub gaps_out: u16,
    /// Border width: 0 (none) or 1.
    pub border: u16,
    /// rounded, square, heavy or double.
    pub corners: String,
    /// Show pane titles in the top border.
    pub titles: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LayoutCfg {
    pub default: String,
    /// Order used by `layout next` / `layout prev`.
    pub cycle: Vec<String>,
    pub master_ratio: f32,
    pub master_count: usize,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Bar {
    pub enabled: bool,
    /// top or bottom.
    pub position: String,
    pub left: Vec<String>,
    pub center: Vec<String>,
    pub right: Vec<String>,
    /// strftime format for the `clock` module.
    pub clock_format: String,
    #[serde(rename = "module")]
    pub modules: Vec<BarModule>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BarModule {
    pub name: String,
    pub command: String,
    /// Seconds between runs.
    #[serde(default = "default_interval")]
    pub interval: u64,
}

fn default_interval() -> u64 {
    5
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Animations {
    pub enabled: bool,
    pub duration_ms: u64,
    /// linear, ease-in, ease-out, ease-in-out, or cubic-bezier(x1, y1, x2, y2).
    pub easing: String,
    pub open: bool,
    pub close: bool,
    pub resize: bool,
    pub workspace: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Mouse {
    pub enabled: bool,
    pub focus_follows_mouse: bool,
    pub drag_resize: bool,
    pub drag_move: bool,
    pub scroll_lines: u16,
    /// Send mouse events to programs that ask for them (vim, htop…).
    pub forward_to_apps: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Workspaces {
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceRule {
    pub index: usize,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub layout: Option<String>,
    /// Programs to open when the session starts.
    #[serde(default)]
    pub startup: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WindowRule {
    /// Glob matched against the program a pane was opened with.
    pub command: Option<String>,
    /// Glob matched against the pane title (applied once, on the first match).
    pub title: Option<String>,
    pub floating: Option<bool>,
    pub workspace: Option<usize>,
    pub width: Option<u16>,
    pub height: Option<u16>,
    pub fullscreen: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Scratchpad {
    /// Program to run; empty means the shell.
    pub command: String,
    /// Fraction of the screen.
    pub width: f32,
    pub height: f32,
}

/// Default bindings, in display order.
pub const DEFAULT_BINDS: &[(&str, &str)] = &[
    ("mod+Enter", "new-pane"),
    ("mod+q", "close"),
    ("mod+h", "focus left"),
    ("mod+j", "focus down"),
    ("mod+k", "focus up"),
    ("mod+l", "focus right"),
    ("mod+shift+h", "move left"),
    ("mod+shift+j", "move down"),
    ("mod+shift+k", "move up"),
    ("mod+shift+l", "move right"),
    ("mod+ctrl+h", "resize left 2"),
    ("mod+ctrl+j", "resize down 1"),
    ("mod+ctrl+k", "resize up 1"),
    ("mod+ctrl+l", "resize right 2"),
    ("mod+Tab", "focus next"),
    ("mod+shift+Tab", "focus prev"),
    ("mod+1", "workspace 1"),
    ("mod+2", "workspace 2"),
    ("mod+3", "workspace 3"),
    ("mod+4", "workspace 4"),
    ("mod+5", "workspace 5"),
    ("mod+6", "workspace 6"),
    ("mod+7", "workspace 7"),
    ("mod+8", "workspace 8"),
    ("mod+9", "workspace 9"),
    ("mod+shift+1", "send 1"),
    ("mod+shift+2", "send 2"),
    ("mod+shift+3", "send 3"),
    ("mod+shift+4", "send 4"),
    ("mod+shift+5", "send 5"),
    ("mod+shift+6", "send 6"),
    ("mod+shift+7", "send 7"),
    ("mod+shift+8", "send 8"),
    ("mod+shift+9", "send 9"),
    ("mod+f", "fullscreen"),
    ("mod+v", "float"),
    ("mod+space", "layout next"),
    ("mod+shift+space", "layout prev"),
    ("mod+equal", "balance"),
    ("mod+s", "scratchpad"),
    ("mod+p", "palette"),
    ("mod+[", "copy-mode"),
    ("mod+slash", "search"),
    ("mod+d", "detach"),
    ("mod+PageUp", "scroll page-up"),
    ("mod+PageDown", "scroll page-down"),
];

impl Default for Config {
    fn default() -> Config {
        Config {
            theme: "catppuccin".into(),
            general: General::default(),
            input: Input::default(),
            appearance: Appearance::default(),
            colors: BTreeMap::new(),
            layout: LayoutCfg::default(),
            bar: Bar::default(),
            animations: Animations::default(),
            mouse: Mouse::default(),
            workspaces: Workspaces::default(),
            workspace_rules: Vec::new(),
            rules: Vec::new(),
            scratchpad: Scratchpad::default(),
            binds: BTreeMap::new(),
            command_binds: BTreeMap::new(),
        }
    }
}

impl Default for General {
    fn default() -> General {
        General { shell: String::new(), scrollback: 10_000, fps: 120, inherit_cwd: true, exit_when_empty: true }
    }
}

impl Default for Input {
    fn default() -> Input {
        Input {
            modifier: "alt".into(),
            leader: String::new(),
            sequence_timeout_ms: 1000,
            modal: false,
            command_mode_key: "ctrl+g".into(),
            kitty_keyboard: true,
            default_binds: true,
        }
    }
}

impl Default for Appearance {
    fn default() -> Appearance {
        Appearance { gaps_in: 0, gaps_out: 0, border: 1, corners: "rounded".into(), titles: true }
    }
}

impl Default for LayoutCfg {
    fn default() -> LayoutCfg {
        LayoutCfg {
            default: "dwindle".into(),
            cycle: ["dwindle", "master-stack", "grid", "monocle", "floating"].map(String::from).to_vec(),
            master_ratio: 0.55,
            master_count: 1,
        }
    }
}

impl Default for Bar {
    fn default() -> Bar {
        Bar {
            enabled: true,
            position: "top".into(),
            left: vec!["workspaces".into(), "layout".into(), "mode".into()],
            center: vec!["title".into()],
            right: vec!["session".into(), "clock".into()],
            clock_format: "%H:%M".into(),
            modules: Vec::new(),
        }
    }
}

impl Default for Animations {
    fn default() -> Animations {
        Animations {
            enabled: true,
            duration_ms: 120,
            easing: "ease-out".into(),
            open: true,
            close: true,
            resize: true,
            workspace: true,
        }
    }
}

impl Default for Mouse {
    fn default() -> Mouse {
        Mouse { enabled: true, focus_follows_mouse: false, drag_resize: true, drag_move: true, scroll_lines: 3, forward_to_apps: true }
    }
}

impl Default for Workspaces {
    fn default() -> Workspaces {
        Workspaces { count: 9 }
    }
}

impl Default for Scratchpad {
    fn default() -> Scratchpad {
        Scratchpad { command: String::new(), width: 0.8, height: 0.5 }
    }
}

impl Config {
    pub fn shell(&self) -> String {
        if !self.general.shell.is_empty() {
            return self.general.shell.clone();
        }
        std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".into())
    }
}

pub fn config_dir() -> PathBuf {
    if let Some(x) = std::env::var_os("TERMNL_CONFIG_DIR") {
        return PathBuf::from(x);
    }
    if let Some(x) = std::env::var_os("XDG_CONFIG_HOME").filter(|x| !x.is_empty()) {
        return PathBuf::from(x).join("termnl");
    }
    let home = std::env::var_os("HOME").unwrap_or_default();
    Path::new(&home).join(".config").join("termnl")
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.toml")
}

/// A config problem with its location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError {
    pub path: PathBuf,
    /// 1-based; 0 when unknown.
    pub line: usize,
    pub col: usize,
    pub msg: String,
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.line > 0 {
            write!(f, "{}:{}:{}: {}", self.path.display(), self.line, self.col, self.msg)
        } else {
            write!(f, "{}: {}", self.path.display(), self.msg)
        }
    }
}

impl ConfigError {
    /// Like Display, but with only the file name (for the narrow bar).
    pub fn short(&self) -> String {
        let name = self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if self.line > 0 { format!("{name}:{}:{}: {}", self.line, self.col, self.msg) } else { format!("{name}: {}", self.msg) }
    }
}

fn line_col(src: &str, offset: usize) -> (usize, usize) {
    let offset = offset.min(src.len());
    let before = &src[..offset];
    let line = before.matches('\n').count() + 1;
    let col = before.rfind('\n').map_or(offset, |i| offset - i - 1) + 1;
    (line, col)
}

/// Find the line where `needle` appears (as a quoted string first, then bare),
/// optionally only after the `[section]` header.
fn locate(src: &str, section: Option<&str>, needle: &str) -> (usize, usize) {
    let start = section
        .and_then(|s| {
            let header = format!("[{s}]");
            let array = format!("[[{s}]]");
            src.find(&array).or_else(|| src.find(&header))
        })
        .unwrap_or(0);
    let hay = &src[start..];
    for pat in [format!("\"{needle}\""), format!("'{needle}'"), needle.to_string()] {
        // Skip matches inside comments.
        let mut from = 0;
        while let Some(i) = hay[from..].find(&pat) {
            let at = start + from + i;
            let line_start = src[..at].rfind('\n').map_or(0, |p| p + 1);
            if !src[line_start..at].contains('#') {
                return line_col(src, at);
            }
            from += i + pat.len();
        }
    }
    if start > 0 { line_col(src, start) } else { (0, 0) }
}

/// Parse and validate config text. `path` is only used in messages.
pub fn parse(src: &str, path: &Path) -> Result<Config, ConfigError> {
    let cfg: Config = toml::from_str(src).map_err(|e| {
        let (line, col) = e.span().map(|s| line_col(src, s.start)).unwrap_or((0, 0));
        ConfigError { path: path.to_path_buf(), line, col, msg: e.message().trim().to_string() }
    })?;
    validate(&cfg).map_err(|(section, needle, msg)| {
        let (line, col) = locate(src, section, &needle);
        ConfigError { path: path.to_path_buf(), line, col, msg }
    })?;
    Ok(cfg)
}

/// Load the config file; a missing file means defaults.
pub fn load(path: &Path) -> Result<Config, ConfigError> {
    match std::fs::read_to_string(path) {
        Ok(src) => parse(&src, path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(ConfigError { path: path.to_path_buf(), line: 0, col: 0, msg: format!("cannot read: {e}") }),
    }
}

type Invalid = (Option<&'static str>, String, String);

fn one_of(section: &'static str, key: &str, value: &str, allowed: &[&str]) -> Result<(), Invalid> {
    if allowed.contains(&value) {
        Ok(())
    } else {
        Err((Some(section), value.to_string(), format!("{section}.{key}: \"{value}\" isn't one of {}", allowed.join(", "))))
    }
}

/// Semantic checks that serde can't express. Returns (section, text to
/// locate, message).
fn validate(cfg: &Config) -> Result<(), Invalid> {
    use crate::command::Command;
    use crate::keymap;
    use crate::layout::LayoutKind;

    let modkey = keymap::parse_modifier(&cfg.input.modifier)
        .map_err(|e| (Some("input"), cfg.input.modifier.clone(), format!("input.modifier: {e}")))?;
    if !cfg.input.leader.is_empty() {
        crate::keys::parse_chord(&cfg.input.leader, modkey)
            .map_err(|e| (Some("input"), cfg.input.leader.clone(), format!("input.leader: {e}")))?;
    }
    crate::keys::parse_chord(&cfg.input.command_mode_key, modkey)
        .map_err(|e| (Some("input"), cfg.input.command_mode_key.clone(), format!("input.command_mode_key: {e}")))?;
    one_of("appearance", "corners", &cfg.appearance.corners, &["rounded", "square", "heavy", "double"])?;
    if cfg.appearance.border > 1 {
        return Err((Some("appearance"), "border".into(), "appearance.border must be 0 or 1".into()));
    }
    one_of("bar", "position", &cfg.bar.position, &["top", "bottom"])?;
    if LayoutKind::parse(&cfg.layout.default).is_none() {
        return Err((Some("layout"), cfg.layout.default.clone(), format!("unknown layout `{}` (dwindle, master-stack, grid, monocle, floating)", cfg.layout.default)));
    }
    for l in &cfg.layout.cycle {
        if LayoutKind::parse(l).is_none() {
            return Err((Some("layout"), l.clone(), format!("layout.cycle: unknown layout `{l}`")));
        }
    }
    if !(0.05..=0.95).contains(&cfg.layout.master_ratio) {
        return Err((Some("layout"), "master_ratio".into(), "layout.master_ratio must be between 0.05 and 0.95".into()));
    }
    crate::anim::Easing::parse(&cfg.animations.easing)
        .map_err(|e| (Some("animations"), cfg.animations.easing.clone(), format!("animations.easing: {e}")))?;
    if cfg.workspaces.count == 0 || cfg.workspaces.count > 99 {
        return Err((Some("workspaces"), "count".into(), "workspaces.count must be between 1 and 99".into()));
    }
    if !(0.1..=1.0).contains(&cfg.scratchpad.width) || !(0.1..=1.0).contains(&cfg.scratchpad.height) {
        return Err((Some("scratchpad"), "width".into(), "scratchpad.width and height are fractions between 0.1 and 1.0".into()));
    }
    for w in &cfg.workspace_rules {
        if w.index == 0 || w.index > 99 {
            return Err((Some("workspace"), format!("index = {}", w.index), format!("[[workspace]] index {} must be between 1 and 99", w.index)));
        }
        if let Some(l) = &w.layout
            && LayoutKind::parse(l).is_none()
        {
            return Err((Some("workspace"), l.clone(), format!("[[workspace]] {}: unknown layout `{l}`", w.index)));
        }
    }
    for r in &cfg.rules {
        if r.command.is_none() && r.title.is_none() {
            return Err((Some("rule"), "[[rule]]".into(), "every [[rule]] needs `command` or `title` to match on".into()));
        }
    }
    let known_modules = ["workspaces", "layout", "mode", "title", "clock", "session"];
    for m in cfg.bar.left.iter().chain(&cfg.bar.center).chain(&cfg.bar.right) {
        if !known_modules.contains(&m.as_str()) && !cfg.bar.modules.iter().any(|x| &x.name == m) {
            return Err((Some("bar"), m.clone(), format!("unknown bar module `{m}`; built-in: {}, or define it with [[bar.module]]", known_modules.join(", "))));
        }
    }
    for (keys, cmd) in cfg.binds.iter().chain(&cfg.command_binds) {
        let leader = (!cfg.input.leader.is_empty()).then(|| crate::keys::parse_chord(&cfg.input.leader, modkey).ok()).flatten();
        keymap::parse_sequence(keys, modkey, leader).map_err(|e| (Some("binds"), keys.clone(), format!("binding \"{keys}\": {e}")))?;
        if cmd != "none" {
            Command::parse(cmd).map_err(|e| (Some("binds"), keys.clone(), format!("binding \"{keys}\" = \"{cmd}\": {e}")))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_text_matches_defaults() {
        let cfg = parse(DEFAULT_CONFIG, Path::new("default.toml")).unwrap();
        assert_eq!(cfg, Config::default());
    }

    #[test]
    fn empty_file_is_default() {
        assert_eq!(parse("", Path::new("x")).unwrap(), Config::default());
    }

    #[test]
    fn syntax_errors_have_line_and_column() {
        let src = "theme = \"nord\"\n[general]\nscrollback = \"lots\"\n";
        let e = parse(src, Path::new("/c.toml")).unwrap_err();
        assert_eq!((e.line, e.col), (3, 14), "{e}");
        assert!(e.to_string().starts_with("/c.toml:3:14: "), "{e}");
    }

    #[test]
    fn unknown_keys_are_rejected() {
        let e = parse("[appearance]\ngap = 2\n", Path::new("c")).unwrap_err();
        assert_eq!(e.line, 2);
        assert!(e.msg.contains("unknown field `gap`"), "{}", e.msg);
    }

    #[test]
    fn semantic_errors_point_at_the_line() {
        let src = "[binds]\n\"mod+t\" = \"new-pane\"\n\"mod+x\" = \"explode\"\n";
        let e = parse(src, Path::new("c")).unwrap_err();
        assert_eq!(e.line, 3, "{e}");
        assert!(e.msg.contains("unknown command `explode`"), "{}", e.msg);

        let src = "[bar]\nposition = \"left\"\n";
        let e = parse(src, Path::new("c")).unwrap_err();
        assert_eq!(e.line, 2);
        assert!(e.msg.contains("top, bottom"));

        let src = "# \"mod+q\" in a comment\n[binds]\n\"mod+hyper+q\" = \"close\"\n";
        let e = parse(src, Path::new("c")).unwrap_err();
        assert_eq!(e.line, 3, "{e}");
    }

    #[test]
    fn full_example_parses() {
        let src = r##"
theme = "gruvbox"
[input]
modifier = "ctrl+alt"
leader = "ctrl+a"
[appearance]
gaps_in = 1
corners = "square"
[colors]
accent = "#ff0000"
[bar]
right = ["load", "clock"]
[[bar.module]]
name = "load"
command = "cat /proc/loadavg"
[[workspace]]
index = 2
layout = "grid"
startup = ["htop"]
[[rule]]
command = "htop"
floating = true
[binds]
"leader c" = "new-pane"
"mod+g s" = "exec git status"
"mod+q" = "none"
"##;
        let cfg = parse(src, Path::new("c")).unwrap();
        assert_eq!(cfg.theme, "gruvbox");
        assert_eq!(cfg.bar.modules[0].interval, 5);
        assert_eq!(cfg.rules[0].floating, Some(true));
        assert_eq!(cfg.workspace_rules[0].startup, vec!["htop"]);
    }
}
