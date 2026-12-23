//! The `mio` event loop for running in-process (no server).

use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Instant;

use mio::unix::SourceFd;
use mio::{Events, Interest, Poll, Token, Waker};

use crate::app::{App, Exit};
use crate::notify::Notifier;
use crate::tty;

const STDIN: Token = Token(0);
const SIGNAL: Token = Token(1);
const WAKER: Token = Token(2);

/// Take over the terminal and run a session in this process until it ends.
pub fn run_local(cfg: crate::config::Config, config_path: std::path::PathBuf) -> crate::error::Result<Exit> {
    if !tty::is_tty(libc::STDIN_FILENO) {
        return Err(crate::err!("termnl needs a terminal on stdin"));
    }
    let mut poll = Poll::new()?;
    let waker = Arc::new(Waker::new(poll.registry(), WAKER)?);
    let (tx, rx) = mpsc::channel();
    let notifier = Notifier::new(tx, Some(waker));

    // SIGWINCH -> self-pipe.
    let (mut sig_rx, sig_tx) = UnixStream::pair()?;
    sig_rx.set_nonblocking(true)?;
    signal_hook::low_level::pipe::register(libc::SIGWINCH, sig_tx)?;

    let (cols, rows) = tty::window_size(libc::STDOUT_FILENO)?;
    let guard = tty::TerminalGuard::take_over()?;
    tty::set_nonblocking(libc::STDIN_FILENO, true)?;

    crate::watch::spawn(config_path.clone(), notifier.clone());
    let mut app = App::new(cols, rows, cfg, notifier);
    app.config_path = config_path;
    app.startup().map_err(crate::error::Error)?;

    let stdin_fd = libc::STDIN_FILENO;
    poll.registry().register(&mut SourceFd(&stdin_fd), STDIN, Interest::READABLE)?;
    let sig_fd = sig_rx.as_raw_fd();
    poll.registry().register(&mut SourceFd(&sig_fd), SIGNAL, Interest::READABLE)?;

    let mut events = Events::with_capacity(64);
    let mut buf = vec![0u8; 64 * 1024];
    let exit = loop {
        let timeout = app.next_deadline().map(|d| d.saturating_duration_since(Instant::now()));
        if let Err(e) = poll.poll(&mut events, timeout)
            && e.kind() != io::ErrorKind::Interrupted
        {
            return Err(e.into());
        }
        let now = Instant::now();
        for ev in events.iter() {
            match ev.token() {
                STDIN => loop {
                    let n = unsafe { libc::read(stdin_fd, buf.as_mut_ptr().cast(), buf.len()) };
                    if n > 0 {
                        app.input(&buf[..n as usize], now);
                    } else if n == 0 {
                        break;
                    } else {
                        break; // EAGAIN or error
                    }
                },
                SIGNAL => {
                    let mut drain = [0u8; 64];
                    while matches!(sig_rx.read(&mut drain), Ok(n) if n > 0) {}
                    if let Ok((c, r)) = tty::window_size(libc::STDOUT_FILENO) {
                        app.resize(c, r);
                    }
                }
                _ => {}
            }
        }
        while let Ok(msg) = rx.try_recv() {
            app.on_msg(msg);
        }
        let out = app.tick(Instant::now());
        if !out.is_empty() {
            tty::write_all_fd(libc::STDOUT_FILENO, &out)?;
        }
        if let Some(exit) = app.exit() {
            break exit;
        }
    };
    let _ = tty::set_nonblocking(libc::STDIN_FILENO, false);
    drop(app);
    drop(guard);
    Ok(exit)
}
