//! A pane: a child process on a PTY plus the terminal grid it draws into.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{Event as TermEvent, EventListener, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config as TermConfig, Term, TermMode};
use alacritty_terminal::vte::ansi::{self, Color as VColor, CursorShape as VShape, NamedColor};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

use crate::frame::{Attrs, Cell, Color, Cursor, CursorShape, Frame, Rect};
use crate::error::{Error, Result};
use crate::notify::{LoopMsg, Notifier, PaneId};

/// Collects events emitted by the terminal while it parses output.
#[derive(Clone, Default)]
pub struct Listener(Arc<Mutex<Vec<TermEvent>>>);

impl EventListener for Listener {
    fn send_event(&self, event: TermEvent) {
        if let Ok(mut q) = self.0.lock() {
            q.push(event);
        }
    }
}

/// Grid size for `Term`.
struct Size {
    cols: usize,
    rows: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

/// What a pane wants the app to do after it processed output.
#[derive(Debug, PartialEq, Eq)]
pub enum PaneEvent {
    TitleChanged,
    Bell,
    /// OSC 52 copy: forward to the host terminal's clipboard.
    Clipboard(String),
}

pub struct SpawnOptions<'a> {
    pub shell: &'a str,
    /// Run this command (through `sh -c`) instead of an interactive shell.
    pub command: Option<&'a str>,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
    pub scrollback: usize,
}

pub struct Pane {
    pub id: PaneId,
    pub term: Term<Listener>,
    parser: ansi::Processor,
    listener: Listener,
    writer: Box<dyn Write + Send>,
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
    /// Title set by the program (OSC 0/2), or the command name.
    pub title: String,
    /// The command the pane was started with (for rules and the palette).
    pub command: String,
    pub cols: u16,
    pub rows: u16,
    /// Set when output arrived since the last frame.
    pub dirty: bool,
    /// Window rules matching on title already applied.
    pub title_rule_applied: bool,
}

impl Pane {
    pub fn spawn(id: PaneId, cols: u16, rows: u16, opts: SpawnOptions<'_>, notifier: Notifier) -> Result<Pane> {
        let cols = cols.max(2);
        let rows = rows.max(1);
        let pty = native_pty_system();
        let pair = pty
            .openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })
            .map_err(|e| Error(format!("cannot open a pty: {e}")))?;

        let (mut cmd, command) = match opts.command {
            Some(c) => {
                let mut b = CommandBuilder::new("/bin/sh");
                b.args(["-c", &format!("exec {c}")]);
                (b, c.to_string())
            }
            None => (CommandBuilder::new(opts.shell), basename(opts.shell).to_string()),
        };
        if let Some(cwd) = &opts.cwd {
            cmd.cwd(cwd);
        } else if let Ok(cwd) = std::env::current_dir() {
            cmd.cwd(cwd);
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("TERM_PROGRAM", "termnl");
        cmd.env("TERMNL_PANE", id.to_string());
        for (k, v) in &opts.env {
            cmd.env(k, v);
        }

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| Error(format!("cannot start `{command}`: {e}")))?;
        drop(pair.slave);
        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| Error(format!("pty reader: {e}")))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|e| Error(format!("pty writer: {e}")))?;

        std::thread::Builder::new()
            .name(format!("pty-{id}"))
            .spawn(move || {
                let mut buf = vec![0u8; 64 * 1024];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            if !notifier.send(LoopMsg::PtyData(id, buf[..n].to_vec())) {
                                return;
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
                notifier.send(LoopMsg::PtyExit(id));
            })
            .map_err(|e| Error(format!("reader thread: {e}")))?;

        let listener = Listener::default();
        let config = TermConfig { scrolling_history: opts.scrollback, kitty_keyboard: false, ..TermConfig::default() };
        let term = Term::new(config, &Size { cols: cols as usize, rows: rows as usize }, listener.clone());

        Ok(Pane {
            id,
            term,
            parser: ansi::Processor::new(),
            listener,
            writer,
            master: pair.master,
            child,
            title: command.clone(),
            command,
            cols,
            rows,
            dirty: true,
            title_rule_applied: false,
        })
    }

    /// Feed PTY output into the terminal and return what the app should act on.
    pub fn process(&mut self, bytes: &[u8]) -> Vec<PaneEvent> {
        self.parser.advance(&mut self.term, bytes);
        self.dirty = true;
        let events: Vec<TermEvent> = match self.listener.0.lock() {
            Ok(mut q) => std::mem::take(&mut *q),
            Err(_) => Vec::new(),
        };
        let mut out = Vec::new();
        for ev in events {
            match ev {
                TermEvent::PtyWrite(s) => self.write(s.as_bytes()),
                TermEvent::Title(t) => {
                    self.title = t;
                    out.push(PaneEvent::TitleChanged);
                }
                TermEvent::ResetTitle => {
                    self.title = self.command.clone();
                    out.push(PaneEvent::TitleChanged);
                }
                TermEvent::ClipboardStore(_, text) => out.push(PaneEvent::Clipboard(text)),
                TermEvent::ClipboardLoad(_, f) => {
                    // We cannot read the host clipboard synchronously; answer empty.
                    let reply = f("");
                    self.write(reply.as_bytes());
                }
                TermEvent::ColorRequest(idx, f) => {
                    let rgb = self.term.colors()[idx].unwrap_or(match idx {
                        256 => ansi::Rgb { r: 0xd0, g: 0xd0, b: 0xd0 },
                        _ => ansi::Rgb { r: 0x10, g: 0x10, b: 0x10 },
                    });
                    let reply = f(rgb);
                    self.write(reply.as_bytes());
                }
                TermEvent::TextAreaSizeRequest(f) => {
                    let reply = f(WindowSize { num_lines: self.rows, num_cols: self.cols, cell_width: 8, cell_height: 16 });
                    self.write(reply.as_bytes());
                }
                TermEvent::Bell => out.push(PaneEvent::Bell),
                _ => {}
            }
        }
        out
    }

    pub fn write(&mut self, bytes: &[u8]) {
        if self.writer.write_all(bytes).is_ok() {
            let _ = self.writer.flush();
        }
    }

    pub fn mode(&self) -> TermMode {
        *self.term.mode()
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        let cols = cols.max(2);
        let rows = rows.max(1);
        if cols == self.cols && rows == self.rows {
            return;
        }
        self.cols = cols;
        self.rows = rows;
        self.term.resize(Size { cols: cols as usize, rows: rows as usize });
        let _ = self.master.resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 });
        self.dirty = true;
    }

    pub fn scroll(&mut self, lines: i32) {
        self.term.scroll_display(Scroll::Delta(lines));
        self.dirty = true;
    }

    pub fn scroll_to_bottom(&mut self) {
        if self.term.grid().display_offset() != 0 {
            self.term.scroll_display(Scroll::Bottom);
            self.dirty = true;
        }
    }

    pub fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    pub fn history_len(&self) -> usize {
        self.term.grid().history_size()
    }

    /// Working directory of the foreground process (Linux: via /proc).
    pub fn cwd(&self) -> Option<PathBuf> {
        let pid = self.master.process_group_leader()?;
        std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
    }

    pub fn kill(&mut self) {
        let _ = self.child.kill();
    }

    /// Draw the visible part of the grid into `frame` at `area` (clipped to `clip`).
    /// Sets the frame cursor when `focused`.
    pub fn draw(&self, frame: &mut Frame, area: Rect, clip: Rect, focused: bool, highlight: Option<&[(Point, Point)]>) {
        let clip = clip.intersect(&area).intersect(&frame.area());
        if clip.is_empty() {
            return;
        }
        let content = self.term.renderable_content();
        let offset = content.display_offset as i32;
        let colors = content.colors;
        let selection = content.selection;

        // Clear the area first so short lines don't leave stale cells.
        for y in clip.y..clip.bottom() {
            for x in clip.x..clip.right() {
                frame.put(x, y, Cell::BLANK);
            }
        }

        for item in content.display_iter {
            let row = item.point.line.0 + offset;
            let col = item.point.column.0;
            if row < 0 {
                continue;
            }
            let x = area.x as i32 + col as i32;
            let y = area.y as i32 + row;
            if x < clip.x as i32 || y < clip.y as i32 || x >= clip.right() as i32 || y >= clip.bottom() as i32 {
                continue;
            }
            let c = item.cell;
            if c.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let mut attrs = 0u16;
            for (f, a) in [
                (Flags::BOLD, Attrs::BOLD),
                (Flags::DIM, Attrs::DIM),
                (Flags::ITALIC, Attrs::ITALIC),
                (Flags::UNDERLINE, Attrs::UNDERLINE),
                (Flags::DOTTED_UNDERLINE, Attrs::UNDERLINE),
                (Flags::DASHED_UNDERLINE, Attrs::UNDERLINE),
                (Flags::DOUBLE_UNDERLINE, Attrs::DOUBLE_UNDERLINE),
                (Flags::UNDERCURL, Attrs::UNDERCURL),
                (Flags::INVERSE, Attrs::INVERSE),
                (Flags::HIDDEN, Attrs::HIDDEN),
                (Flags::STRIKEOUT, Attrs::STRIKE),
            ] {
                if c.flags.contains(f) {
                    attrs |= a;
                }
            }
            let point = item.point;
            let selected = selection.is_some_and(|s| s.contains(point))
                || highlight.is_some_and(|h| h.iter().any(|(a, b)| point_in(point, *a, *b)));
            if selected {
                attrs ^= Attrs::INVERSE;
            }
            if c.flags.contains(Flags::WIDE_CHAR) {
                attrs |= Attrs::WIDE;
            }
            let link = c.hyperlink().map(|h| Arc::<str>::from(format!("id={};{}", h.id(), h.uri())));
            let zw = c.zerowidth().map(Arc::<[char]>::from);
            let cell = Cell {
                ch: if c.flags.contains(Flags::HIDDEN) { ' ' } else { c.c },
                zw,
                fg: map_color(c.fg, colors),
                bg: map_color(c.bg, colors),
                ul: c.underline_color().map(|u| map_color(u, colors)).unwrap_or_default(),
                attrs: Attrs(attrs),
                link,
            };
            // A wide char whose right half falls outside the clip would spill over.
            if cell.attrs.has(Attrs::WIDE) && x + 1 >= clip.right() as i32 {
                frame.put(x as u16, y as u16, Cell { ch: ' ', zw: None, attrs: Attrs(0), ..cell });
            } else {
                frame.put(x as u16, y as u16, cell);
            }
        }

        if focused {
            let cur = content.cursor;
            let row = cur.point.line.0 + offset;
            let x = area.x as i32 + cur.point.column.0 as i32;
            let y = area.y as i32 + row;
            let shape = match cur.shape {
                VShape::Hidden => None,
                VShape::Underline => Some(CursorShape::Underline),
                VShape::Beam => Some(CursorShape::Bar),
                _ => Some(CursorShape::Block),
            };
            if let Some(shape) = shape
                && row >= 0
                && clip.contains(x as u16, y as u16)
            {
                let blink = self.term.cursor_style().blinking;
                frame.cursor = Some(Cursor { x: x as u16, y: y as u16, shape, blink });
            }
        }
    }

    /// Text of the visible screen (for tests and `termnl msg capture`).
    pub fn screen_text(&self) -> String {
        let grid = self.term.grid();
        let mut out = String::new();
        for line in 0..grid.screen_lines() {
            let row = &grid[Line(line as i32)];
            let mut s = String::new();
            for col in 0..grid.columns() {
                let c = &row[Column(col)];
                if !c.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    s.push(c.c);
                }
            }
            out.push_str(s.trim_end());
            out.push('\n');
        }
        out
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.try_wait();
    }
}

fn point_in(p: Point, a: Point, b: Point) -> bool {
    p >= a && p <= b
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn map_color(c: VColor, colors: &alacritty_terminal::term::color::Colors) -> Color {
    match c {
        VColor::Spec(rgb) => Color::Rgb(rgb.r, rgb.g, rgb.b),
        VColor::Indexed(i) => match colors[i as usize] {
            Some(rgb) => Color::Rgb(rgb.r, rgb.g, rgb.b),
            None => Color::Indexed(i),
        },
        VColor::Named(n) => {
            let idx = n as usize;
            if let Some(rgb) = colors[idx] {
                return Color::Rgb(rgb.r, rgb.g, rgb.b);
            }
            match n {
                NamedColor::Foreground
                | NamedColor::Background
                | NamedColor::Cursor
                | NamedColor::BrightForeground
                | NamedColor::DimForeground => Color::Default,
                _ if idx < 16 => Color::Indexed(idx as u8),
                // Dim variants map onto the base color.
                _ => Color::Indexed((idx - NamedColor::DimBlack as usize) as u8),
            }
        }
    }
}
