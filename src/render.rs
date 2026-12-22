//! Cell-diff renderer: compares the new frame with the last one and emits the
//! fewest escape sequences it can, as one buffer per frame, wrapped in
//! synchronized-output markers (DEC mode 2026) when the terminal supports it.

use std::fmt::Write as _;

use crate::frame::{Attrs, Cell, Color, CursorShape, Frame};

#[derive(Default)]
pub struct Renderer {
    prev: Option<Frame>,
    /// Use DEC 2026 synchronized output.
    pub sync: bool,
    last_cursor_style: Option<(CursorShape, bool)>,
}

/// Pen state the terminal is currently in.
#[derive(Clone, PartialEq, Eq)]
struct Pen {
    fg: Color,
    bg: Color,
    ul: Color,
    attrs: u16,
}

impl Renderer {
    pub fn new() -> Renderer {
        Renderer::default()
    }

    /// Forget the previous frame so the next render repaints everything
    /// (after attach, resize, or anything that may have garbled the screen).
    pub fn invalidate(&mut self) {
        self.prev = None;
        self.last_cursor_style = None;
    }

    /// Render `frame` into `out`. Returns false when nothing changed.
    pub fn render(&mut self, frame: &Frame, out: &mut Vec<u8>) -> bool {
        let full = match &self.prev {
            Some(p) => p.w != frame.w || p.h != frame.h,
            None => true,
        };
        let mut s = String::with_capacity(if full { frame.cells.len() * 4 } else { 256 });
        if full {
            s.push_str("\x1b[0m\x1b[H\x1b[2J");
        }

        let mut pen = Pen { fg: Color::Default, bg: Color::Default, ul: Color::Default, attrs: 0 };
        let mut link: Option<&str> = None;
        // Where the terminal cursor is, if known.
        let mut at: Option<(u16, u16)> = None;
        let mut wrote_any = false;

        for y in 0..frame.h {
            for x in 0..frame.w {
                let i = y as usize * frame.w as usize + x as usize;
                let cell = &frame.cells[i];
                if cell.attrs.has(Attrs::SPACER) {
                    continue;
                }
                if !full
                    && let Some(prev) = &self.prev
                {
                    let old = &prev.cells[i];
                    // A wide char's spacer may change on its own; compare both halves.
                    let next_same = !cell.attrs.has(Attrs::WIDE)
                        || prev.cells.get(i + 1) == frame.cells.get(i + 1);
                    if old == cell && next_same {
                        continue;
                    }
                }
                if !wrote_any {
                    wrote_any = true;
                    s.push_str("\x1b[?25l");
                }
                match at {
                    Some((ax, ay)) if ay == y && ax == x => {}
                    // A short run of unchanged plain cells is cheaper to rewrite
                    // than a cursor-position sequence.
                    Some((ax, ay))
                        if ay == y
                            && ax < x
                            && x - ax <= 4
                            && (ax..x).all(|gx| {
                                let c = &frame.cells[y as usize * frame.w as usize + gx as usize];
                                c.attrs.0 & (Attrs::WIDE | Attrs::SPACER) == 0 && c.zw.is_none() && c.link.as_deref() == link
                            }) =>
                    {
                        for gx in ax..x {
                            let gap = &frame.cells[y as usize * frame.w as usize + gx as usize];
                            write_pen(&mut s, &mut pen, gap);
                            s.push(if gap.ch < ' ' { ' ' } else { gap.ch });
                        }
                    }
                    _ => {
                        let _ = write!(s, "\x1b[{};{}H", y + 1, x + 1);
                    }
                }
                write_pen(&mut s, &mut pen, cell);
                let cell_link = cell.link.as_deref();
                if cell_link != link {
                    match cell_link {
                        Some(l) => {
                            let (params, uri) = l.split_once(';').unwrap_or(("", l));
                            let _ = write!(s, "\x1b]8;{params};{uri}\x1b\\");
                        }
                        None => s.push_str("\x1b]8;;\x1b\\"),
                    }
                    link = cell_link;
                }
                let ch = if cell.ch < ' ' || cell.ch == '\x7f' { ' ' } else { cell.ch };
                s.push(ch);
                let mut width = 1;
                if let Some(zw) = &cell.zw {
                    s.extend(zw.iter());
                }
                if cell.attrs.has(Attrs::WIDE) {
                    width = 2;
                }
                // After wide or combining characters, don't trust the terminal's
                // idea of the cursor column; reposition explicitly next time.
                at = if width == 1 && cell.zw.is_none() && x + 1 < frame.w { Some((x + 1, y)) } else { None };
            }
        }
        if link.is_some() {
            s.push_str("\x1b]8;;\x1b\\");
        }
        if pen != (Pen { fg: Color::Default, bg: Color::Default, ul: Color::Default, attrs: 0 }) {
            s.push_str("\x1b[0m");
        }

        let cursor_changed = self.prev.as_ref().is_none_or(|p| p.cursor != frame.cursor);
        if wrote_any || cursor_changed {
            match frame.cursor {
                Some(c) => {
                    let style = (c.shape, c.blink);
                    if self.last_cursor_style != Some(style) {
                        let code = match (c.shape, c.blink) {
                            (CursorShape::Block, true) => 1,
                            (CursorShape::Block, false) => 2,
                            (CursorShape::Underline, true) => 3,
                            (CursorShape::Underline, false) => 4,
                            (CursorShape::Bar, true) => 5,
                            (CursorShape::Bar, false) => 6,
                        };
                        let _ = write!(s, "\x1b[{code} q");
                        self.last_cursor_style = Some(style);
                    }
                    let _ = write!(s, "\x1b[{};{}H\x1b[?25h", c.y + 1, c.x + 1);
                }
                None => s.push_str("\x1b[?25l"),
            }
        }

        if s.is_empty() {
            return false;
        }
        if self.sync {
            out.extend_from_slice(b"\x1b[?2026h");
        }
        out.extend_from_slice(s.as_bytes());
        if self.sync {
            out.extend_from_slice(b"\x1b[?2026l");
        }
        match &mut self.prev {
            Some(p) if p.w == frame.w && p.h == frame.h => p.clone_from(frame),
            _ => self.prev = Some(frame.clone()),
        }
        true
    }
}

fn color_sgr(s: &mut String, c: Color, base: u8) {
    // base: 30 for fg, 40 for bg, 58 handled separately.
    match c {
        Color::Default => {
            let _ = write!(s, "{}", base + 9);
        }
        Color::Indexed(n) if n < 8 => {
            let _ = write!(s, "{}", base + n);
        }
        Color::Indexed(n) if n < 16 => {
            let _ = write!(s, "{}", base + 60 + n - 8);
        }
        Color::Indexed(n) => {
            let _ = write!(s, "{};5;{}", base + 8, n);
        }
        Color::Rgb(r, g, b) => {
            let _ = write!(s, "{};2;{};{};{}", base + 8, r, g, b);
        }
    }
}

fn write_pen(s: &mut String, pen: &mut Pen, cell: &Cell) {
    let attrs = cell.attrs.0 & Attrs::STYLE_MASK;
    if pen.fg == cell.fg && pen.bg == cell.bg && pen.ul == cell.ul && pen.attrs == attrs {
        return;
    }
    s.push_str("\x1b[");
    let mut first = true;
    let mut sep = |s: &mut String| {
        if !first {
            s.push(';');
        }
        first = false;
    };
    if pen.attrs != attrs {
        // Reset and re-apply; simpler and robust across terminals.
        sep(s);
        s.push('0');
        *pen = Pen { fg: Color::Default, bg: Color::Default, ul: Color::Default, attrs: 0 };
        for (bit, code) in [
            (Attrs::BOLD, "1"),
            (Attrs::DIM, "2"),
            (Attrs::ITALIC, "3"),
            (Attrs::BLINK, "5"),
            (Attrs::INVERSE, "7"),
            (Attrs::HIDDEN, "8"),
            (Attrs::STRIKE, "9"),
        ] {
            if attrs & bit != 0 {
                sep(s);
                s.push_str(code);
            }
        }
        if attrs & Attrs::UNDERCURL != 0 {
            sep(s);
            s.push_str("4:3");
        } else if attrs & Attrs::DOUBLE_UNDERLINE != 0 {
            sep(s);
            s.push_str("21");
        } else if attrs & Attrs::UNDERLINE != 0 {
            sep(s);
            s.push('4');
        }
        pen.attrs = attrs;
    }
    if pen.fg != cell.fg {
        sep(s);
        color_sgr(s, cell.fg, 30);
        pen.fg = cell.fg;
    }
    if pen.bg != cell.bg {
        sep(s);
        color_sgr(s, cell.bg, 40);
        pen.bg = cell.bg;
    }
    if pen.ul != cell.ul {
        sep(s);
        match cell.ul {
            Color::Default => s.push_str("59"),
            Color::Indexed(n) => {
                let _ = write!(s, "58;5;{n}");
            }
            Color::Rgb(r, g, b) => {
                let _ = write!(s, "58;2;{r};{g};{b}");
            }
        }
        pen.ul = cell.ul;
    }
    s.push('m');
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::Style;

    fn render(r: &mut Renderer, f: &Frame) -> String {
        let mut out = Vec::new();
        r.render(f, &mut out);
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn unchanged_frame_writes_nothing() {
        let mut r = Renderer::new();
        let f = Frame::new(10, 3);
        assert!(!render(&mut r, &f).is_empty());
        assert!(render(&mut r, &f).is_empty());
    }

    #[test]
    fn only_changed_cells_are_written() {
        let mut r = Renderer::new();
        let mut f = Frame::new(10, 3);
        render(&mut r, &f);
        f.text(4, 1, "hi", Style::default(), 10);
        let s = render(&mut r, &f);
        assert!(s.contains("\x1b[2;5Hhi"), "{s:?}");
        assert!(!s.contains("\x1b[2J"));
    }

    #[test]
    fn colors_and_sync() {
        let mut r = Renderer::new();
        r.sync = true;
        let mut f = Frame::new(4, 1);
        f.text(0, 0, "x", Style::new(Color::Rgb(1, 2, 3), Color::Indexed(9)).bold(), 4);
        let s = render(&mut r, &f);
        assert!(s.starts_with("\x1b[?2026h") && s.ends_with("\x1b[?2026l"));
        assert!(s.contains("\x1b[0;1;38;2;1;2;3;101mx"), "{s:?}");
    }

    #[test]
    fn resize_forces_full_redraw() {
        let mut r = Renderer::new();
        render(&mut r, &Frame::new(4, 2));
        let s = render(&mut r, &Frame::new(5, 2));
        assert!(s.contains("\x1b[2J"));
    }
}
