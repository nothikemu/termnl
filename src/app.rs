//! The application state machine. I/O-agnostic: bytes in, frames out.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::frame::{Frame, Rect};
use crate::input::{InputEvent, Parser};
use crate::keys;
use crate::notify::{LoopMsg, Notifier, PaneId};
use crate::pane::{Pane, PaneEvent, SpawnOptions};
use crate::render::Renderer;

/// How long a lone ESC may wait for the rest of a sequence.
const ESC_TIMEOUT: Duration = Duration::from_millis(25);
const FRAME_INTERVAL: Duration = Duration::from_millis(8);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    /// Every pane closed or the user quit.
    Quit,
    /// The user detached; the session keeps running (server mode).
    Detach,
}

pub struct App {
    pub cols: u16,
    pub rows: u16,
    panes: HashMap<PaneId, Pane>,
    focused: Option<PaneId>,
    next_id: PaneId,
    notifier: Notifier,
    parser: Parser,
    input_at: Option<Instant>,
    renderer: Renderer,
    frame: Frame,
    dirty: bool,
    last_frame: Option<Instant>,
    out: Vec<u8>,
    exit: Option<Exit>,
}

impl App {
    pub fn new(cols: u16, rows: u16, notifier: Notifier) -> App {
        App {
            cols,
            rows,
            panes: HashMap::new(),
            focused: None,
            next_id: 1,
            notifier,
            parser: Parser::new(),
            input_at: None,
            renderer: Renderer::new(),
            frame: Frame::new(cols, rows),
            dirty: true,
            last_frame: None,
            out: Vec::new(),
            exit: None,
        }
    }

    pub fn exit(&self) -> Option<Exit> {
        self.exit
    }

    pub fn open_pane(&mut self, command: Option<&str>) -> Result<PaneId, crate::error::Error> {
        let id = self.next_id;
        self.next_id += 1;
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
        let opts = SpawnOptions { shell: &shell, command, cwd: None, env: Vec::new(), scrollback: 10_000 };
        let pane = Pane::spawn(id, self.cols, self.rows, opts, self.notifier.clone())?;
        self.panes.insert(id, pane);
        self.focused = Some(id);
        self.dirty = true;
        Ok(id)
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.cols = cols;
        self.rows = rows;
        for p in self.panes.values_mut() {
            p.resize(cols, rows);
        }
        self.renderer.invalidate();
        self.dirty = true;
    }

    pub fn input(&mut self, bytes: &[u8], now: Instant) {
        let events = self.parser.feed(bytes);
        self.input_at = self.parser.has_pending().then_some(now);
        for ev in events {
            self.handle_event(ev);
        }
    }

    fn handle_event(&mut self, ev: InputEvent) {
        match ev {
            InputEvent::Key(k) => {
                if let Some(p) = self.focused.and_then(|id| self.panes.get_mut(&id)) {
                    p.scroll_to_bottom();
                    let app_cursor = p.mode().contains(alacritty_terminal::term::TermMode::APP_CURSOR);
                    let bytes = keys::encode(&k, app_cursor);
                    p.write(&bytes);
                }
            }
            InputEvent::Paste(data) => {
                if let Some(p) = self.focused.and_then(|id| self.panes.get_mut(&id)) {
                    if p.mode().contains(alacritty_terminal::term::TermMode::BRACKETED_PASTE) {
                        p.write(b"\x1b[200~");
                        p.write(&data);
                        p.write(b"\x1b[201~");
                    } else {
                        p.write(&data);
                    }
                }
            }
            InputEvent::SyncOutput(on) => self.renderer.sync = on,
            InputEvent::Mouse(_) | InputEvent::Focus(_) | InputEvent::KittyKeyboard => {}
        }
    }

    pub fn on_msg(&mut self, msg: LoopMsg) {
        match msg {
            LoopMsg::PtyData(id, data) => {
                let Some(p) = self.panes.get_mut(&id) else { return };
                for ev in p.process(&data) {
                    match ev {
                        PaneEvent::Clipboard(text) => self.out.extend_from_slice(osc52(&text).as_bytes()),
                        PaneEvent::Bell => self.out.push(0x07),
                        PaneEvent::TitleChanged => {}
                    }
                }
                self.dirty = true;
            }
            LoopMsg::PtyExit(id) => {
                self.panes.remove(&id);
                if self.focused == Some(id) {
                    self.focused = self.panes.keys().next().copied();
                }
                if self.panes.is_empty() {
                    self.exit = Some(Exit::Quit);
                }
                self.dirty = true;
            }
            LoopMsg::Module(..) => {}
        }
    }

    /// When the loop must wake up next, if ever.
    pub fn next_deadline(&self) -> Option<Instant> {
        let mut d: Option<Instant> = None;
        let mut min = |t: Instant| d = Some(d.map_or(t, |x: Instant| x.min(t)));
        if let Some(t) = self.input_at {
            min(t + ESC_TIMEOUT);
        }
        if self.dirty {
            min(self.last_frame.map_or_else(Instant::now, |t| t + FRAME_INTERVAL));
        }
        d
    }

    /// Run timers and render if due. Returns bytes to write to the terminal.
    pub fn tick(&mut self, now: Instant) -> Vec<u8> {
        if let Some(t) = self.input_at
            && now >= t + ESC_TIMEOUT
        {
            self.input_at = None;
            for ev in self.parser.flush() {
                self.handle_event(ev);
            }
        }
        if self.dirty && self.last_frame.is_none_or(|t| now >= t + FRAME_INTERVAL) {
            self.draw();
            let mut buf = std::mem::take(&mut self.out);
            self.renderer.render(&self.frame, &mut buf);
            self.dirty = false;
            self.last_frame = Some(now);
            return buf;
        }
        std::mem::take(&mut self.out)
    }

    fn draw(&mut self) {
        if self.frame.w != self.cols || self.frame.h != self.rows {
            self.frame = Frame::new(self.cols, self.rows);
        }
        self.frame.cursor = None;
        let area = Rect::new(0, 0, self.cols, self.rows);
        if let Some(p) = self.focused.and_then(|id| self.panes.get(&id)) {
            p.draw(&mut self.frame, area, area, true, None);
        }
    }
}

/// OSC 52 sequence that sets the host clipboard.
pub fn osc52(text: &str) -> String {
    format!("\x1b]52;c;{}\x07", base64(text.as_bytes()))
}

pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64_matches_rfc4648() {
        assert_eq!(super::base64(b""), "");
        assert_eq!(super::base64(b"f"), "Zg==");
        assert_eq!(super::base64(b"fo"), "Zm8=");
        assert_eq!(super::base64(b"foobar"), "Zm9vYmFy");
    }
}
