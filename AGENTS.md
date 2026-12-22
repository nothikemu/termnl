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
| module        | role |
|---------------|------|
| `main.rs`     | CLI entry: parses args, dispatches to client/server/in-process runner |
| `cli.rs`      | hand-rolled argument parsing |
| `tty.rs`      | raw mode (termios), window size, terminal setup/teardown sequences |
| `input.rs`    | parses raw terminal bytes into keys, mouse, paste, focus and replies |
| `keys.rs`     | `Key`/`Mods` types, chord parsing (`"mod+shift+h"`), encoding keys for a PTY |
| `pane.rs`     | a PTY child + `alacritty_terminal::Term` + reader thread |
| `frame.rs`    | screen cell buffer and drawing helpers (text, boxes, fill) |
| `render.rs`   | diffs two frames into one batched escape-sequence write |
| `app.rs`      | the `App`: all state, command execution, input routing, frame composition |
| `runner.rs`   | the `mio` event loop shared by in-process and server modes |

More modules are added per milestone; keep this table current.

## Code style
- Rust 2024, `cargo fmt` defaults, no `unsafe` outside `tty.rs` and small libc helpers.
- The layout engine (`layout.rs`) is pure: no I/O, no globals. Test it.
- Prefer plain structs and enums over trait objects. No `unwrap()` on I/O paths;
  bubble `io::Result` up, or log and continue for per-pane failures.
- Keep dependencies few. Ask whether `libc` or 30 lines of code would do first.
- One write to the terminal per frame. Never write to stdout outside the renderer.
- User-facing strings (errors, palette entries) are plain and specific.
