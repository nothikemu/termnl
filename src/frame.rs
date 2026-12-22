//! The composed screen: a grid of styled cells plus a cursor, with drawing helpers.

use std::sync::Arc;
use unicode_width::UnicodeWidthChar;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Color {
    #[default]
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

impl Color {
    /// Parse `#rrggbb`, `#rgb`, `default`, a 0-255 index, or a basic color name.
    pub fn parse(s: &str) -> Option<Color> {
        let s = s.trim();
        if let Some(hex) = s.strip_prefix('#') {
            let v = |i: usize, n: usize| u8::from_str_radix(&hex[i..i + n], 16).ok();
            return match hex.len() {
                6 => Some(Color::Rgb(v(0, 2)?, v(2, 2)?, v(4, 2)?)),
                3 => Some(Color::Rgb(v(0, 1)? * 17, v(1, 1)? * 17, v(2, 1)? * 17)),
                _ => None,
            };
        }
        if let Ok(n) = s.parse::<u8>() {
            return Some(Color::Indexed(n));
        }
        let names = [
            "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
            "bright-black", "bright-red", "bright-green", "bright-yellow", "bright-blue",
            "bright-magenta", "bright-cyan", "bright-white",
        ];
        let lower = s.to_ascii_lowercase().replace('_', "-");
        if lower == "default" || lower == "none" {
            return Some(Color::Default);
        }
        names.iter().position(|n| *n == lower).map(|i| Color::Indexed(i as u8))
    }

    pub fn lerp(self, other: Color, t: f32) -> Color {
        match (self.rgb(), other.rgb()) {
            (Some(a), Some(b)) => {
                let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
                Color::Rgb(m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
            }
            _ => {
                if t < 0.5 {
                    self
                } else {
                    other
                }
            }
        }
    }

    fn rgb(self) -> Option<(u8, u8, u8)> {
        match self {
            Color::Rgb(r, g, b) => Some((r, g, b)),
            _ => None,
        }
    }
}

/// Text attributes (bit set).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Attrs(pub u16);

impl Attrs {
    pub const BOLD: u16 = 1;
    pub const DIM: u16 = 2;
    pub const ITALIC: u16 = 4;
    pub const UNDERLINE: u16 = 8;
    pub const BLINK: u16 = 16;
    pub const INVERSE: u16 = 32;
    pub const HIDDEN: u16 = 64;
    pub const STRIKE: u16 = 128;
    pub const DOUBLE_UNDERLINE: u16 = 256;
    pub const UNDERCURL: u16 = 512;
    /// The cell holds a double-width character.
    pub const WIDE: u16 = 1 << 14;
    /// The cell is the right half of a double-width character.
    pub const SPACER: u16 = 1 << 15;
    pub const STYLE_MASK: u16 = 0x3ff;

    pub fn has(self, bit: u16) -> bool {
        self.0 & bit != 0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub fg: Color,
    pub bg: Color,
    pub attrs: u16,
}

impl Style {
    pub const fn new(fg: Color, bg: Color) -> Style {
        Style { fg, bg, attrs: 0 }
    }
    pub const fn bold(mut self) -> Style {
        self.attrs |= Attrs::BOLD;
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    /// Combining characters that follow `ch`.
    pub zw: Option<Arc<[char]>>,
    pub fg: Color,
    pub bg: Color,
    pub ul: Color,
    pub attrs: Attrs,
    /// OSC 8 hyperlink as `params;uri`.
    pub link: Option<Arc<str>>,
}

impl Default for Cell {
    fn default() -> Cell {
        Cell::BLANK
    }
}

impl Cell {
    pub const BLANK: Cell = Cell {
        ch: ' ',
        zw: None,
        fg: Color::Default,
        bg: Color::Default,
        ul: Color::Default,
        attrs: Attrs(0),
        link: None,
    };

    pub fn styled(ch: char, style: Style) -> Cell {
        Cell { ch, fg: style.fg, bg: style.bg, attrs: Attrs(style.attrs), ..Cell::BLANK }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
}

impl Rect {
    pub const fn new(x: u16, y: u16, w: u16, h: u16) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn right(&self) -> u16 {
        self.x + self.w
    }
    pub fn bottom(&self) -> u16 {
        self.y + self.h
    }
    pub fn contains(&self, x: u16, y: u16) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    pub fn is_empty(&self) -> bool {
        self.w == 0 || self.h == 0
    }
    /// Shrink by `n` cells on every side.
    pub fn inset(&self, n: u16) -> Rect {
        let n2 = n.saturating_mul(2);
        Rect {
            x: self.x + n.min(self.w / 2),
            y: self.y + n.min(self.h / 2),
            w: self.w.saturating_sub(n2),
            h: self.h.saturating_sub(n2),
        }
    }
    pub fn intersect(&self, o: &Rect) -> Rect {
        let x = self.x.max(o.x);
        let y = self.y.max(o.y);
        let r = self.right().min(o.right());
        let b = self.bottom().min(o.bottom());
        Rect { x, y, w: r.saturating_sub(x), h: b.saturating_sub(y) }
    }
    pub fn center(&self) -> (u16, u16) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorShape {
    #[default]
    Block,
    Underline,
    Bar,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub x: u16,
    pub y: u16,
    pub shape: CursorShape,
    pub blink: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub w: u16,
    pub h: u16,
    pub cells: Vec<Cell>,
    pub cursor: Option<Cursor>,
}

/// Border glyph set.
pub struct BoxChars {
    pub h: char,
    pub v: char,
    pub tl: char,
    pub tr: char,
    pub bl: char,
    pub br: char,
}

pub const ROUNDED: BoxChars = BoxChars { h: '─', v: '│', tl: '╭', tr: '╮', bl: '╰', br: '╯' };
pub const SQUARE: BoxChars = BoxChars { h: '─', v: '│', tl: '┌', tr: '┐', bl: '└', br: '┘' };
pub const HEAVY: BoxChars = BoxChars { h: '━', v: '┃', tl: '┏', tr: '┓', bl: '┗', br: '┛' };
pub const DOUBLE: BoxChars = BoxChars { h: '═', v: '║', tl: '╔', tr: '╗', bl: '╚', br: '╝' };

pub fn char_width(c: char) -> u16 {
    c.width().unwrap_or(0) as u16
}

pub fn str_width(s: &str) -> u16 {
    s.chars().map(char_width).sum()
}

/// Truncate `s` to at most `max` columns, adding `…` when cut.
pub fn truncate(s: &str, max: u16) -> String {
    if str_width(s) <= max {
        return s.to_string();
    }
    if max == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut w = 0;
    for c in s.chars() {
        let cw = char_width(c);
        if w + cw > max - 1 {
            break;
        }
        out.push(c);
        w += cw;
    }
    out.push('…');
    out
}

impl Frame {
    pub fn new(w: u16, h: u16) -> Frame {
        Frame { w, h, cells: vec![Cell::BLANK; w as usize * h as usize], cursor: None }
    }

    pub fn area(&self) -> Rect {
        Rect::new(0, 0, self.w, self.h)
    }

    fn idx(&self, x: u16, y: u16) -> usize {
        y as usize * self.w as usize + x as usize
    }

    pub fn get(&self, x: u16, y: u16) -> Option<&Cell> {
        (x < self.w && y < self.h).then(|| &self.cells[self.idx(x, y)])
    }

    pub fn get_mut(&mut self, x: u16, y: u16) -> Option<&mut Cell> {
        if x < self.w && y < self.h {
            let i = self.idx(x, y);
            Some(&mut self.cells[i])
        } else {
            None
        }
    }

    /// Put a cell, keeping wide characters consistent: overwriting half of a
    /// wide character blanks the other half.
    pub fn put(&mut self, x: u16, y: u16, cell: Cell) {
        if x >= self.w || y >= self.h {
            return;
        }
        let i = self.idx(x, y);
        if self.cells[i].attrs.has(Attrs::SPACER) && x > 0 {
            let j = i - 1;
            self.cells[j].ch = ' ';
            self.cells[j].attrs.0 &= !Attrs::WIDE;
        }
        if self.cells[i].attrs.has(Attrs::WIDE) && x + 1 < self.w {
            let j = i + 1;
            self.cells[j].ch = ' ';
            self.cells[j].attrs.0 &= !Attrs::SPACER;
        }
        let wide = cell.attrs.has(Attrs::WIDE);
        if wide && x + 1 >= self.w {
            // No room for the right half: draw a blank instead.
            self.cells[i] = Cell { ch: ' ', zw: None, attrs: Attrs(cell.attrs.0 & !Attrs::WIDE), ..cell };
            return;
        }
        let bg = cell.bg;
        let fg = cell.fg;
        self.cells[i] = cell;
        if wide {
            let j = i + 1;
            if self.cells[j].attrs.has(Attrs::WIDE) && x + 2 < self.w {
                self.cells[j + 1].ch = ' ';
                self.cells[j + 1].attrs.0 &= !Attrs::SPACER;
            }
            self.cells[j] = Cell { ch: ' ', fg, bg, attrs: Attrs(Attrs::SPACER), ..Cell::BLANK };
        }
    }

    /// Draw text starting at (x, y), clipped to `max_x` (exclusive). Returns the next x.
    pub fn text(&mut self, x: u16, y: u16, s: &str, style: Style, max_x: u16) -> u16 {
        let max_x = max_x.min(self.w);
        let mut cx = x;
        for c in s.chars() {
            let cw = char_width(c);
            if cw == 0 {
                continue;
            }
            if cx + cw > max_x {
                break;
            }
            let mut cell = Cell::styled(c, style);
            if cw == 2 {
                cell.attrs.0 |= Attrs::WIDE;
            }
            self.put(cx, y, cell);
            cx += cw;
        }
        cx
    }

    pub fn fill(&mut self, r: Rect, ch: char, style: Style) {
        let r = r.intersect(&self.area());
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                self.put(x, y, Cell::styled(ch, style));
            }
        }
    }

    /// Set the background of every cell in `r` without touching the text.
    pub fn tint_bg(&mut self, r: Rect, bg: Color) {
        let r = r.intersect(&self.area());
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                let i = self.idx(x, y);
                self.cells[i].bg = bg;
            }
        }
    }

    pub fn draw_box(&mut self, r: Rect, chars: &BoxChars, style: Style) {
        if r.w < 2 || r.h < 2 {
            return;
        }
        let (x0, y0, x1, y1) = (r.x, r.y, r.right() - 1, r.bottom() - 1);
        self.put(x0, y0, Cell::styled(chars.tl, style));
        self.put(x1, y0, Cell::styled(chars.tr, style));
        self.put(x0, y1, Cell::styled(chars.bl, style));
        self.put(x1, y1, Cell::styled(chars.br, style));
        for x in x0 + 1..x1 {
            self.put(x, y0, Cell::styled(chars.h, style));
            self.put(x, y1, Cell::styled(chars.h, style));
        }
        for y in y0 + 1..y1 {
            self.put(x0, y, Cell::styled(chars.v, style));
            self.put(x1, y, Cell::styled(chars.v, style));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_chars_take_two_cells() {
        let mut f = Frame::new(6, 1);
        let end = f.text(0, 0, "a界b", Style::default(), 6);
        assert_eq!(end, 4);
        assert!(f.get(1, 0).unwrap().attrs.has(Attrs::WIDE));
        assert!(f.get(2, 0).unwrap().attrs.has(Attrs::SPACER));
        // Overwriting the spacer clears the wide char's left half.
        f.put(2, 0, Cell::styled('x', Style::default()));
        assert_eq!(f.get(1, 0).unwrap().ch, ' ');
        assert!(!f.get(1, 0).unwrap().attrs.has(Attrs::WIDE));
    }

    #[test]
    fn truncates_with_ellipsis() {
        assert_eq!(truncate("hello world", 5), "hell…");
        assert_eq!(truncate("hi", 5), "hi");
    }

    #[test]
    fn parses_colors() {
        assert_eq!(Color::parse("#ff0080"), Some(Color::Rgb(255, 0, 128)));
        assert_eq!(Color::parse("#fff"), Some(Color::Rgb(255, 255, 255)));
        assert_eq!(Color::parse("bright-blue"), Some(Color::Indexed(12)));
        assert_eq!(Color::parse("208"), Some(Color::Indexed(208)));
        assert_eq!(Color::parse("#zz0000"), None);
    }
}
