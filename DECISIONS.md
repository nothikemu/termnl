# Decisions

Ambiguities resolved with a sensible default. Newest at the bottom.

1. **Name and location.** The project is called `termnl` (renamed from the
   brief's "termy" at the owner's request). It lives in `/home/lohith/termnl`
   because the session's working directory was an unrelated, non-empty repo.
2. **Terminal emulation via `alacritty_terminal`** rather than raw `vte`: it
   provides the grid, scrollback, alt screen, OSC 8/52, wide chars, vi-mode
   cursor, selection and regex search, which copy mode reuses.
3. **No crossterm.** Raw mode and window size use `libc` termios/ioctl, and
   input bytes are parsed by our own parser. This keeps the `App` able to run
   inside a server that only sees bytes from a socket.
4. **PTY reads on threads, everything else on one `mio` loop.** `portable-pty`
   readers are blocking; one thread per pane sends chunks over a channel and
   wakes the loop with a `mio::Waker`. No timers run while idle.
5. **One tree per workspace, used by every tiled layout.** Dwindle reads the
   split tree directly; master-stack, grid and monocle read its leaf order. So
   switching layouts never loses panes, and swapping panes is a leaf swap.
6. **Floating is per pane, and `floating` is also a layout.** Switching a
   workspace to the floating layout floats every pane at its current geometry;
   switching back tiles them again in their previous order.
7. **Every pane gets its own border box** (Hyprland style), with its title in
   the top border. `border = 0` gives borderless panes with no titles.
8. **`close` kills the pane at once** (SIGKILL via the PTY child handle) rather
   than asking the program to exit; this matches tmux's `kill-pane`.
9. **Modal input:** with `input.modal = true`, normal mode passes every key
   through except `command_mode_key` and leader sequences (a configured leader
   is an explicit opt-in, so it keeps working). Command mode accepts every
   `mod` binding without `mod` plus `[command_binds]`, swallows unbound keys,
   and stays active until Esc or `command_mode_key`, like a Hyprland submap.
10. **Unbound sequences:** a failed `mod…` sequence forwards its keys to the
    program; a failed leader sequence is swallowed (tmux behaviour). Pressing
    the leader twice sends it to the program.
11. **Kitty keyboard protocol:** termnl queries support at startup and, if the
    terminal answers, pushes flag 1 (disambiguate). Programs inside panes get
    legacy xterm key encoding; termnl does not pass the kitty protocol through.
12. **Mouse:** the top border of a pane is its title bar (drag to swap tiled
    panes or move floating ones); side and bottom borders resize. For a
    horizontal border line, the lower pane's top row stays a title bar and
    the upper pane's bottom row is the resize handle. Shift+click always goes
    to termnl, never to the program, so a pane can be focused from inside vim.
    Scrolling over a full-screen program without mouse support sends arrow
    keys (alternate scroll), like most terminals.
13. **Bar shows workspaces 1..count always** (active highlighted, occupied
    brighter, empty dim), plus any higher-numbered workspace that has panes.
14. **Window rules** apply when a pane opens (matched on its program) or the
    first time its title matches (`title`), never again for that pane, so a
    rule can't fight the user moving the pane afterwards.
15. **Startup programs** from `[[workspace]] startup` open when a session is
    created; a plain shell opens on workspace 1 unless startup already put
    something there.
16. **Palette and copy mode**: the palette lists panes, commands, layouts,
    workspaces and themes; Enter on text that matches nothing runs it as a
    command line. Copy mode reuses alacritty's vi cursor and regex search;
    yank sends OSC 52 to the host terminal. Keys with the modifier still run
    bindings while in copy mode.
17. **Animations tween pane boxes, not pane contents.** The PTY is resized to
    the final size at once; during the tween the program's grid is drawn
    clipped inside the moving box. Mouse drags and terminal resizes never
    animate, so they track the pointer exactly. Workspace switches render
    both workspaces off-screen and slide them horizontally; the scratchpad
    drops down by growing from the top edge.
18. **Hot reload** watches the config directory with inotify on Linux (no
    wakeups while idle) and polls mtimes once a second elsewhere. A broken
    config never replaces a working one: the error shows in the bar with
    file name, line and column. Layouts set by `[[workspace]]` rules are only
    re-applied when that rule changes, so a layout picked by hand survives
    unrelated edits. Startup programs never re-run on reload.
19. **One server process per session**, started with `setsid` from the
    binary itself (`termnl server NAME`), socket at
    `$XDG_RUNTIME_DIR/termnl/NAME.sock` (else `/tmp/termnl-$UID`, mode 0700).
    One client is attached at a time; a new attach detaches the old one.
    `msg`, `ls` and `kill` are one-shot connections answered with a reply.
    Starting termnl inside a session is refused (nesting) unless
    `TERMNL_SESSION` is unset.
