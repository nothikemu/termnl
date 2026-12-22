//! Raw mode, window size, and the escape sequences that take over / restore
//! the host terminal. All `unsafe` libc calls for the controlling terminal live here.

use std::io::{self, Write};
use std::os::fd::RawFd;

/// Sequences written when termnl takes over a terminal.
/// Alt screen, hide cursor, button-event mouse + SGR encoding, bracketed paste,
/// focus events, and a DECRQM query for synchronized output (mode 2026) and a
/// kitty keyboard flags query, whose replies the input parser recognises.
pub const SETUP: &str = concat!(
    "\x1b[?1049h", // alternate screen
    "\x1b[?25l",   // hide cursor
    "\x1b[?1002h", // button-event mouse tracking (press, release, drag)
    "\x1b[?1006h", // SGR mouse encoding
    "\x1b[?2004h", // bracketed paste
    "\x1b[?1004h", // focus in/out
    "\x1b[?2026$p", // query synchronized output support
    "\x1b[?u",     // query kitty keyboard protocol support
    "\x1b[H\x1b[2J",
);

/// Sequences that undo `SETUP` (plus anything the renderer may have turned on).
pub const TEARDOWN: &str = concat!(
    "\x1b[<u",     // pop kitty keyboard flags (ignored if never pushed)
    "\x1b[?1004l",
    "\x1b[?2004l",
    "\x1b[?1006l",
    "\x1b[?1002l",
    "\x1b[?1000l",
    "\x1b[0m",
    "\x1b[0 q",    // default cursor shape
    "\x1b[?25h",
    "\x1b[?1049l",
);

/// Saved terminal attributes; restores them on drop.
pub struct RawMode {
    fd: RawFd,
    saved: libc::termios,
}

impl RawMode {
    pub fn enable(fd: RawFd) -> io::Result<RawMode> {
        // SAFETY: termios is plain old data; tcgetattr fills it.
        let mut saved: libc::termios = unsafe { std::mem::zeroed() };
        if unsafe { libc::tcgetattr(fd, &mut saved) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let mut raw = saved;
        unsafe { libc::cfmakeraw(&mut raw) };
        if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &raw) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(RawMode { fd, saved })
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        unsafe { libc::tcsetattr(self.fd, libc::TCSANOW, &self.saved) };
    }
}

/// Columns and rows of the terminal on `fd`.
pub fn window_size(fd: RawFd) -> io::Result<(u16, u16)> {
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    if unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, &mut ws) } != 0 {
        return Err(io::Error::last_os_error());
    }
    if ws.ws_col == 0 || ws.ws_row == 0 {
        return Ok((80, 24));
    }
    Ok((ws.ws_col, ws.ws_row))
}

pub fn is_tty(fd: RawFd) -> bool {
    unsafe { libc::isatty(fd) == 1 }
}

pub fn set_nonblocking(fd: RawFd, on: bool) -> io::Result<()> {
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    let flags = if on { flags | libc::O_NONBLOCK } else { flags & !libc::O_NONBLOCK };
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flags) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Write all of `buf` to a possibly non-blocking fd, waiting with poll(2) on EAGAIN.
pub fn write_all_fd(fd: RawFd, mut buf: &[u8]) -> io::Result<()> {
    while !buf.is_empty() {
        let n = unsafe { libc::write(fd, buf.as_ptr().cast(), buf.len()) };
        if n < 0 {
            let err = io::Error::last_os_error();
            match err.kind() {
                io::ErrorKind::Interrupted => continue,
                io::ErrorKind::WouldBlock => {
                    let mut pfd = libc::pollfd { fd, events: libc::POLLOUT, revents: 0 };
                    unsafe { libc::poll(&mut pfd, 1, 1000) };
                    continue;
                }
                _ => return Err(err),
            }
        }
        buf = &buf[n as usize..];
    }
    Ok(())
}

/// Takes over the terminal on stdin/stdout and restores it on drop.
pub struct TerminalGuard {
    _raw: RawMode,
}

impl TerminalGuard {
    pub fn take_over() -> io::Result<TerminalGuard> {
        let raw = RawMode::enable(libc::STDIN_FILENO)?;
        let mut out = io::stdout().lock();
        out.write_all(SETUP.as_bytes())?;
        out.flush()?;
        Ok(TerminalGuard { _raw: raw })
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = set_nonblocking(libc::STDOUT_FILENO, false);
        let mut out = io::stdout().lock();
        let _ = out.write_all(TEARDOWN.as_bytes());
        let _ = out.flush();
    }
}
