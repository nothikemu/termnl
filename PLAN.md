# termnl — plan

A terminal multiplexer + tiling window manager that runs inside any terminal.

## Architecture (one paragraph)
An `App` owns all state (workspaces, panes, config) and is I/O-agnostic:
raw input bytes go in (`App::input`), a rendered frame comes out
(`App::render` → one `Vec<u8>` per frame). A runner owns the `mio` event
loop: in-process for `--no-server`, or inside a background server that
streams frames to a thin client over a Unix socket. Each pane is a
`portable-pty` child plus an `alacritty_terminal::Term` grid; a reader
thread per pane forwards PTY bytes to the loop through a channel + `mio::Waker`.
Layout is a pure function: `(LayoutKind, &Tree, Rect, &Params) -> Vec<(PaneId, Rect)>`.

## Milestones
- [x] 1. Project setup, AGENTS.md, single pane with a PTY and a cell-diff renderer
- [x] 2. Layout engine (dwindle, master-stack, grid, monocle, floating), splits, unit tests
- [x] 3. Config loading, keymap parser, default keybindings, tests
- [x] 4. Mouse support (focus, border drag, title drag, scroll, forwarding)
- [x] 5. Workspaces, scratchpad, bar, themes
- [x] 6. Animations and hot reload
- [x] 7. Server, attach/detach, `termnl ls/kill/msg`
- [x] 8. Docs site in docs/index.html (install, keybindings, config examples, roadmap)

## Done means
`cargo build --release`, `cargo clippy`, `cargo test` pass; `termnl` launches,
splits, exits with the terminal restored; the site (docs/index.html) and default config match the code.
