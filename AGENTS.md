# AGENTS.md — termnl

Context for future sessions. Read this, then `PLAN.md` and `DECISIONS.md`.

## Commands
```sh
cargo build                 # debug build
cargo build --release       # release build (target/release/termnl)
cargo clippy --all-targets  # must be warning-free
cargo test                  # unit tests (layout, keymap, config, input, render)
cargo run -- --no-server    # run in-process, no background server (easiest to debug)
cargo run -- --print-default-config
```
Every milestone ends with build + clippy + test passing, then a git commit.

## Module layout (`src/`)
| module | role |
|---|---|
| `main.rs` | CLI entry: dispatches to check-config, client, server or in-process runner |
| `cli.rs` | hand-rolled argument parsing and usage text |
| `config.rs` | `Config` structs + defaults, TOML loading, validation with file:line:col errors |
| `default_config.toml` | the commented default config (`--print-default-config`); a test keeps it equal to `Config::default()` |
| `theme.rs` | theme colors; built-ins embedded from `themes/*.toml`, user themes in `~/.config/termnl/themes/` |
| `command.rs` | the command language shared by bindings, palette and `termnl msg` |
| `keys.rs` | `Key`/`Mods`, canonical key form, chord parsing, encoding keys for a PTY |
| `keymap.rs` | binding trie: sequences, leader, timeouts, command-mode table |
| `input.rs` | raw host-terminal bytes → keys, mouse, paste, focus, capability replies |
| `layout.rs` | **pure** layout engine (tree + rect → rects, dividers, neighbors); heavily tested |
| `workspace.rs` | per-workspace tree, floating panes, focus history, zoom |
| `pane.rs` | PTY child + `alacritty_terminal::Term` + reader thread; draws its grid into a frame |
| `frame.rs` | cell buffer, colors, rects, drawing helpers |
| `render.rs` | diffs frames into one escape-sequence write (DEC 2026 when supported) |
| `anim.rs` | easing curves (named + cubic-bezier) and rect tweens |
| `util.rs` | strftime, glob, fuzzy match, custom bar module threads |
| `notify.rs` | `LoopMsg` + `Notifier` (channel + mio waker) |
| `tty.rs` | raw mode, window size, setup/teardown escape sequences |
| `runner.rs` | the `mio` event loop |
| `watch.rs` | config/theme file watcher (inotify, polling fallback) → `LoopMsg::ConfigChanged` |
| `protocol.rs` | client/server wire messages (`[kind][len][payload]`) |
| `session.rs` | socket directory, session listing/naming, one-shot control commands |
| `server.rs` | background session server: owns the `App`, one attached client, control connections |
| `client.rs` | spawns the server, attaches: raw mode, forwards input/resize, writes frames |
| `app/mod.rs` | `App` state, config application, pane lifecycle, layout pass, key routing, timers |
| `app/commands.rs` | executing every `Command` |
| `app/draw.rs` | composing a frame: panes, borders, titles, overlays |
| `app/mouse.rs` | mouse hit-testing, drags, forwarding to programs |
| `app/bar.rs` | the status bar modules and click regions |
| `app/palette.rs` | fuzzy command palette |
| `app/copy.rs` | vim-style copy mode and search |

Testing a live session: there is no TTY in CI, so drive the binary through a
pseudo-terminal (e.g. Python `pty` + `pyte`) and assert on the screen.

## Code style
- Rust 2024, `cargo fmt` defaults, no `unsafe` outside `tty.rs` and small libc helpers.
- The layout engine (`layout.rs`) is pure: no I/O, no globals. Test it.
- Prefer plain structs and enums over trait objects. No `unwrap()` on I/O paths;
  bubble `io::Result` up, or log and continue for per-pane failures.
- Keep dependencies few. Ask whether `libc` or 30 lines of code would do first.
- One write to the terminal per frame. Never write to stdout outside the renderer.
- User-facing strings (errors, palette entries) are plain and specific.
