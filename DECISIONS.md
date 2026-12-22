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
