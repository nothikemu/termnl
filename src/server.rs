//! The background server: owns one session's `App` and serves it to one
//! attached client at a time over a Unix socket. Other connections are
//! one-shot control requests (`termnl msg`, `ls`, `kill`).

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream as StdUnixStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Instant, SystemTime};

use mio::net::{UnixListener, UnixStream};
use mio::unix::SourceFd;
use mio::{Events, Interest, Poll, Token, Waker};

use crate::app::{App, Exit};
use crate::command::Command;
use crate::config::Config;
use crate::notify::Notifier;
use crate::protocol::{ExitReason, Msg};

const LISTENER: Token = Token(0);
const WAKER: Token = Token(1);
const SIGNAL: Token = Token(2);
const FIRST_CONN: usize = 10;

struct Conn {
    stream: UnixStream,
    rbuf: Vec<u8>,
    wbuf: Vec<u8>,
    /// Close once `wbuf` is flushed.
    closing: bool,
}

impl Conn {
    fn send(&mut self, m: &Msg) {
        self.wbuf.extend_from_slice(&m.encode());
    }

    /// Write as much as possible. Returns false if the peer is gone.
    fn flush(&mut self) -> bool {
        while !self.wbuf.is_empty() {
            match self.stream.write(&self.wbuf) {
                Ok(0) => return false,
                Ok(n) => {
                    self.wbuf.drain(..n);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return true,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return false,
            }
        }
        true
    }
}

/// Run the server for session `name` until the session ends.
pub fn run(name: &str, cfg: Config, config_path: PathBuf, cols: u16, rows: u16) -> crate::error::Result<()> {
    let path = crate::session::socket_path(name)?;
    if StdUnixStream::connect(&path).is_ok() {
        return Err(crate::err!("session `{name}` is already running"));
    }
    let _ = std::fs::remove_file(&path);
    let mut listener = UnixListener::bind(&path)?;
    let _cleanup = RemoveOnDrop(path.clone());

    let mut poll = Poll::new()?;
    let waker = Arc::new(Waker::new(poll.registry(), WAKER)?);
    let (tx, rx) = mpsc::channel();
    let notifier = Notifier::new(tx, Some(waker));
    poll.registry().register(&mut listener, LISTENER, Interest::READABLE)?;

    // SIGTERM/SIGINT end the session cleanly; SIGHUP is ignored.
    let (mut sig_rx, sig_tx) = StdUnixStream::pair()?;
    sig_rx.set_nonblocking(true)?;
    for sig in [libc::SIGTERM, libc::SIGINT] {
        signal_hook::low_level::pipe::register(sig, sig_tx.try_clone()?)?;
    }
    unsafe { libc::signal(libc::SIGHUP, libc::SIG_IGN) };
    let sig_fd = sig_rx.as_raw_fd();
    poll.registry().register(&mut SourceFd(&sig_fd), SIGNAL, Interest::READABLE)?;

    crate::watch::spawn(config_path.clone(), notifier.clone());
    let mut app = App::new(cols, rows, cfg, notifier);
    app.config_path = config_path;
    app.session = name.to_string();
    app.detachable = true;
    app.startup().map_err(crate::error::Error)?;

    let started = SystemTime::now();
    let mut conns: HashMap<Token, Conn> = HashMap::new();
    let mut attached: Option<Token> = None;
    let mut next = FIRST_CONN;
    let mut events = Events::with_capacity(64);

    loop {
        let timeout = app.next_deadline().map(|d| d.saturating_duration_since(Instant::now()));
        if let Err(e) = poll.poll(&mut events, timeout)
            && e.kind() != io::ErrorKind::Interrupted
        {
            return Err(e.into());
        }
        let now = Instant::now();
        let mut quit = false;
        for ev in events.iter() {
            match ev.token() {
                LISTENER => {
                    while let Ok((mut stream, _)) = listener.accept() {
                        let t = Token(next);
                        next += 1;
                        poll.registry().register(&mut stream, t, Interest::READABLE)?;
                        conns.insert(t, Conn { stream, rbuf: Vec::new(), wbuf: Vec::new(), closing: false });
                    }
                }
                WAKER => {}
                SIGNAL => {
                    let mut drain = [0u8; 64];
                    while matches!(sig_rx.read(&mut drain), Ok(n) if n > 0) {}
                    quit = true;
                }
                t => {
                    let mut gone = false;
                    let mut msgs = Vec::new();
                    if let Some(c) = conns.get_mut(&t) {
                        if ev.is_readable() {
                            let mut buf = [0u8; 65536];
                            loop {
                                match c.stream.read(&mut buf) {
                                    Ok(0) => {
                                        gone = true;
                                        break;
                                    }
                                    Ok(n) => c.rbuf.extend_from_slice(&buf[..n]),
                                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                                    Err(_) => {
                                        gone = true;
                                        break;
                                    }
                                }
                            }
                            loop {
                                match Msg::decode(&mut c.rbuf) {
                                    Ok(Some(m)) => msgs.push(m),
                                    Ok(None) => break,
                                    Err(_) => {
                                        gone = true;
                                        break;
                                    }
                                }
                            }
                        }
                        if ev.is_writable() && !c.flush() {
                            gone = true;
                        }
                    }
                    for m in msgs {
                        match m {
                            Msg::Hello { cols, rows } => {
                                if let Some(old) = attached.filter(|o| *o != t)
                                    && let Some(oc) = conns.get_mut(&old)
                                {
                                    oc.send(&Msg::Exit(ExitReason::Replaced));
                                    oc.closing = true;
                                }
                                attached = Some(t);
                                app.client_attached(cols, rows);
                            }
                            Msg::Input(b) if attached == Some(t) => app.input(&b, now),
                            Msg::Resize { cols, rows } if attached == Some(t) => app.resize(cols, rows),
                            Msg::Command(line) => {
                                let reply = control(&mut app, name, &line, attached.is_some(), started);
                                if let Some(c) = conns.get_mut(&t) {
                                    c.send(&reply);
                                    c.closing = true;
                                }
                            }
                            _ => {}
                        }
                    }
                    if gone {
                        if let Some(mut c) = conns.remove(&t) {
                            let _ = poll.registry().deregister(&mut c.stream);
                        }
                        if attached == Some(t) {
                            attached = None;
                        }
                    }
                }
            }
        }
        while let Ok(msg) = rx.try_recv() {
            app.on_msg(msg);
        }
        let out = app.tick(Instant::now());
        if let Some(t) = attached
            && !out.is_empty()
            && let Some(c) = conns.get_mut(&t)
        {
            c.send(&Msg::Output(out));
        }
        match app.exit() {
            Some(Exit::Detach) => {
                app.clear_exit();
                if let Some(t) = attached.take()
                    && let Some(c) = conns.get_mut(&t)
                {
                    c.send(&Msg::Exit(ExitReason::Detach));
                    c.closing = true;
                }
            }
            Some(Exit::Quit) => quit = true,
            None => {}
        }
        if quit {
            for c in conns.values_mut() {
                c.send(&Msg::Exit(ExitReason::Quit));
                let _ = c.stream.write_all(&std::mem::take(&mut c.wbuf));
            }
            return Ok(());
        }
        let mut dead = Vec::new();
        for (t, c) in conns.iter_mut() {
            if !c.flush() || (c.closing && c.wbuf.is_empty()) {
                dead.push(*t);
                continue;
            }
            let interest = if c.wbuf.is_empty() { Interest::READABLE } else { Interest::READABLE | Interest::WRITABLE };
            let _ = poll.registry().reregister(&mut c.stream, *t, interest);
        }
        for t in dead {
            if let Some(mut c) = conns.remove(&t) {
                let _ = poll.registry().deregister(&mut c.stream);
            }
            if attached == Some(t) {
                attached = None;
            }
        }
    }
}

/// Answer a control command.
fn control(app: &mut App, name: &str, line: &str, attached: bool, started: SystemTime) -> Msg {
    let line = line.trim();
    if line == "session-info" {
        let age = SystemTime::now().duration_since(started).unwrap_or_default().as_secs();
        let age = if age < 120 { format!("{age}s") } else if age < 7200 { format!("{}m", age / 60) } else { format!("{}h", age / 3600) };
        let (p, w) = (app.pane_count(), app.workspaces_in_use());
        return Msg::Reply(format!(
            "{name}: {p} pane{}, {w} workspace{} in use, up {age}{}",
            if p == 1 { "" } else { "s" },
            if w == 1 { "" } else { "s" },
            if attached { " (attached)" } else { "" }
        ));
    }
    if line == "help" {
        let mut out = String::new();
        for (name, args, desc) in crate::command::COMMANDS {
            out.push_str(&format!("{:<28} {desc}\n", format!("{name} {args}").trim_end()));
        }
        return Msg::Reply(out);
    }
    match Command::parse(line) {
        Ok(Command::Detach) if !attached => Msg::Error("no client is attached".into()),
        Ok(cmd) => match app.execute(cmd) {
            Ok(out) => Msg::Reply(out.unwrap_or_default()),
            Err(e) => Msg::Error(e),
        },
        Err(e) => Msg::Error(e),
    }
}

struct RemoveOnDrop(PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
