//! The attaching client: puts the terminal in raw mode, forwards input and
//! size changes to the server and writes its frames to stdout.

use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

use mio::unix::SourceFd;
use mio::{Events, Interest, Poll, Token};

use crate::error::Result;
use crate::protocol::{ExitReason, Msg};
use crate::tty;

const STDIN: Token = Token(0);
const SOCK: Token = Token(1);
const SIGNAL: Token = Token(2);

/// Start a detached server for `name` and wait for its socket.
pub fn spawn_server(name: &str, config: Option<&Path>, cols: u16, rows: u16) -> Result<()> {
    use std::os::unix::process::CommandExt;
    let exe = std::env::current_exe()?;
    let mut cmd = std::process::Command::new(exe);
    if let Some(c) = config {
        cmd.arg("-c").arg(c);
    }
    cmd.arg("server").arg(name);
    cmd.env("TERMNL_SIZE", format!("{cols}x{rows}"));
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped());
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = cmd.spawn()?;
    let path = crate::session::socket_path(name)?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        if UnixStream::connect(&path).is_ok() {
            // Reap it in the background when it exits.
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            return Ok(());
        }
        if let Some(status) = child.try_wait()? {
            let mut err = String::new();
            if let Some(mut e) = child.stderr.take() {
                let _ = e.read_to_string(&mut err);
            }
            return Err(crate::err!("server exited ({status}): {}", err.trim()));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Err(crate::err!("timed out waiting for session `{name}` to start"))
}

/// Attach to session `name` until detach or exit. Returns how it ended.
pub fn attach(name: &str) -> Result<ExitReason> {
    if !tty::is_tty(libc::STDIN_FILENO) {
        return Err(crate::err!("termnl needs a terminal on stdin"));
    }
    let path = crate::session::socket_path(name)?;
    let mut sock = UnixStream::connect(&path).map_err(|e| crate::err!("no session `{name}` ({e})"))?;
    let (cols, rows) = tty::window_size(libc::STDOUT_FILENO)?;
    sock.write_all(&Msg::Hello { cols, rows }.encode())?;
    sock.set_nonblocking(true)?;

    let (mut sig_rx, sig_tx) = UnixStream::pair()?;
    sig_rx.set_nonblocking(true)?;
    signal_hook::low_level::pipe::register(libc::SIGWINCH, sig_tx)?;

    let mut poll = Poll::new()?;
    let guard = tty::TerminalGuard::take_over()?;
    tty::set_nonblocking(libc::STDIN_FILENO, true)?;
    let stdin_fd = libc::STDIN_FILENO;
    poll.registry().register(&mut SourceFd(&stdin_fd), STDIN, Interest::READABLE)?;
    let sock_fd = sock.as_raw_fd();
    poll.registry().register(&mut SourceFd(&sock_fd), SOCK, Interest::READABLE)?;
    let sig_fd = sig_rx.as_raw_fd();
    poll.registry().register(&mut SourceFd(&sig_fd), SIGNAL, Interest::READABLE)?;

    let mut events = Events::with_capacity(16);
    let mut buf = vec![0u8; 64 * 1024];
    let mut rbuf = Vec::new();
    let reason = 'outer: loop {
        if let Err(e) = poll.poll(&mut events, None)
            && e.kind() != io::ErrorKind::Interrupted
        {
            break Err(e.into());
        }
        for ev in events.iter() {
            match ev.token() {
                STDIN => loop {
                    let n = unsafe { libc::read(stdin_fd, buf.as_mut_ptr().cast(), buf.len()) };
                    if n <= 0 {
                        break;
                    }
                    if send(&mut sock, &Msg::Input(buf[..n as usize].to_vec())).is_err() {
                        break 'outer Ok(ExitReason::Quit);
                    }
                },
                SIGNAL => {
                    let mut drain = [0u8; 64];
                    while matches!(sig_rx.read(&mut drain), Ok(n) if n > 0) {}
                    if let Ok((cols, rows)) = tty::window_size(libc::STDOUT_FILENO) {
                        let _ = send(&mut sock, &Msg::Resize { cols, rows });
                    }
                }
                SOCK => {
                    loop {
                        match sock.read(&mut buf) {
                            Ok(0) => break 'outer Ok(ExitReason::Quit),
                            Ok(n) => rbuf.extend_from_slice(&buf[..n]),
                            Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                            Err(_) => break 'outer Ok(ExitReason::Quit),
                        }
                    }
                    loop {
                        match Msg::decode(&mut rbuf) {
                            Ok(Some(Msg::Output(b))) => tty::write_all_fd(libc::STDOUT_FILENO, &b)?,
                            Ok(Some(Msg::Exit(r))) => break 'outer Ok(r),
                            Ok(Some(_)) => {}
                            Ok(None) => break,
                            Err(e) => break 'outer Err(e.into()),
                        }
                    }
                }
                _ => {}
            }
        }
    };
    let _ = tty::set_nonblocking(libc::STDIN_FILENO, false);
    drop(guard);
    reason
}

/// Blocking-ish write on the non-blocking socket.
fn send(sock: &mut UnixStream, m: &Msg) -> io::Result<()> {
    let data = m.encode();
    let mut off = 0;
    while off < data.len() {
        match sock.write(&data[off..]) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => off += n,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(1)),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
