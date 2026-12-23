# termnl

A tiling window manager for your terminal. termnl runs inside any terminal
emulator and splits it into panes with automatic layouts, workspaces,
floating windows, a dropdown scratchpad, a bar, themes and smooth animations.
It's a single Rust binary with no ncurses dependency.

Sessions run in a background server, so you can detach (`Alt+d`) and come
back later with `termnl attach`.

## Install

Requires Rust 1.85+ (edition 2024) on Linux or another Unix.

```sh
git clone <this repo> termnl && cd termnl
cargo install --path .        # installs ~/.cargo/bin/termnl
```

Or build without installing: `cargo build --release` produces `target/release/termnl`.

## Usage

```
termnl                      start a new session and attach to it
termnl new -s NAME          start a session with a name
termnl attach [NAME]        attach (defaults to the most recent session)
termnl ls                   list sessions
termnl kill [NAME|--all]    end a session
termnl msg [-s NAME] CMD    run a command in a session (like hyprctl)
termnl msg help             list every command
termnl check-config         validate your config file
termnl --print-default-config
termnl --no-server          run in-process without a server (no detach)
```

`termnl msg` takes the same commands as key bindings and the palette, for
example `termnl msg layout grid`, `termnl msg new-pane htop` or
`termnl msg list-panes`. Inside a session, `$TERMNL_SESSION` is set, so
`termnl msg` targets the current session.

## Default keys

`mod` is **Alt** by default (`input.modifier`).

| Key | Action |
|---|---|
| `mod+Enter` | new pane |
| `mod+q` | close pane |
| `mod+h/j/k/l` | focus left/down/up/right |
| `mod+shift+h/j/k/l` | move pane |
| `mod+ctrl+h/j/k/l` | resize pane |
| `mod+Tab` / `mod+shift+Tab` | focus next / previous |
| `mod+1..9` | switch to workspace |
| `mod+shift+1..9` | send pane to workspace |
| `mod+f` | fullscreen (zoom) |
| `mod+v` | toggle floating |
| `mod+space` / `mod+shift+space` | next / previous layout |
| `mod+equal` | balance splits |
| `mod+s` | dropdown scratchpad |
| `mod+p` | command palette (fuzzy) |
| `mod+[` | copy mode (vim keys, `/` search, `v`/`V`/`ctrl+v`, `y` yanks via OSC 52) |
| `mod+slash` | search scrollback |
| `mod+PageUp/PageDown` | scroll |
| `mod+d` | detach |

**Mouse:** click to focus, drag borders to resize, drag a title bar to swap
panes (or to move a floating pane), drag a floating pane's edge to resize it,
scroll for scrollback, click workspaces in the bar. Mouse events go to
programs that ask for them (vim, htop…). Hold Shift to give a click to termnl.

## Layouts

`dwindle` (default, binary splits), `master-stack`, `grid`, `monocle` and
`floating`. Any pane can float on top of any layout.

## Configuration

`~/.config/termnl/config.toml` (or `$XDG_CONFIG_HOME/termnl/`). Every
option, with its default, is in `termnl --print-default-config`. Changes apply
as soon as you save the file. If the new config has an error, termnl keeps
the old one and shows `config.toml:LINE:COL: message` in the bar.

```toml
theme = "tokyonight"      # catppuccin, gruvbox, nord, tokyonight, mono, or ~/.config/termnl/themes/NAME.toml

[input]
modifier = "super"        # alt, ctrl, super, or combinations like "ctrl+alt"
leader = "ctrl+a"         # tmux-style prefix; use "leader x" in binds
modal = false             # true: keys go to termnl only in command mode (ctrl+g)

[appearance]
gaps_in = 1
gaps_out = 1
corners = "square"        # rounded, square, heavy, double

[animations]
duration_ms = 150
easing = "cubic-bezier(0.2, 0.9, 0.1, 1.0)"

[binds]
"mod+t" = "new-pane htop"
"mod+g s" = "exec git status > /tmp/st"   # multi-key sequence
"leader c" = "new-pane"
"mod+q" = "none"                           # unbind a default

[[workspace]]
index = 2
name = "mon"
layout = "grid"
startup = ["htop", "watch -n1 df -h"]

[[rule]]
command = "htop"
floating = true
width = 0.6
height = 0.6

[[bar.module]]
name = "load"
command = "cut -d' ' -f1 /proc/loadavg"
interval = 5

[bar]
right = ["load", "session", "clock"]
```

### Themes

A theme file sets colors such as `active_border`, `inactive_border`,
`bar_bg`, `accent` and `selection_bg` (see `themes/*.toml` in this repo for the
full list). Override single colors in `[colors]` in your config.

## Terminal support

256 colors and truecolor, bold/italic/underline styles, alternate screen,
bracketed paste, focus events, OSC 52 clipboard, OSC 8 links, wide Unicode,
synchronized output (DEC 2026) and the kitty keyboard protocol when the outer
terminal supports them. Each pane has its own scrollback (`general.scrollback`).

## Roadmap

- Plugins (an optional Lua scripting feature behind a cargo feature flag)
- Image protocols (kitty graphics, sixel) passed through to panes
- Remote client: attach to a session on another machine over SSH
- Session persistence across server restarts

## Development

See `AGENTS.md` for module layout and conventions, `PLAN.md` for milestones
and `DECISIONS.md` for design choices.

```sh
cargo build && cargo clippy --all-targets && cargo test
```
