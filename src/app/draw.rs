//! Composing a frame: panes, borders, titles, bar and overlays.

use super::App;
use crate::frame::{self, BoxChars, Cell, Frame, Rect, Style};
use crate::workspace::Placement;

impl App {
    pub(super) fn box_chars(&self) -> &'static BoxChars {
        match self.cfg.appearance.corners.as_str() {
            "square" => &frame::SQUARE,
            "heavy" => &frame::HEAVY,
            "double" => &frame::DOUBLE,
            _ => &frame::ROUNDED,
        }
    }

    pub(super) fn draw(&mut self) {
        if self.frame.w != self.cols || self.frame.h != self.rows {
            self.frame = Frame::new(self.cols, self.rows);
        }
        let mut frame = std::mem::replace(&mut self.frame, Frame::new(0, 0));
        frame.cursor = None;
        frame.fill(frame.area(), ' ', Style::default());

        let focused = self.focused();
        let screen = frame.area();
        let placements = self.placements.clone();
        for pl in &placements {
            self.draw_pane(&mut frame, pl, focused == Some(pl.id), screen);
        }
        if self.scratch_visible
            && let (Some(id), Some(r)) = (self.scratch, self.scratch_rect())
        {
            let pl = Placement { id, rect: r, floating: true };
            self.draw_pane(&mut frame, &pl, true, screen);
        }
        if self.cfg.bar.enabled {
            self.draw_bar(&mut frame);
        } else {
            self.draw_status(&mut frame);
        }
        if let Some(id) = self.copy.as_ref().map(|c| c.pane)
            && let Some(pl) = self.placements.iter().find(|p| p.id == id).copied().or_else(|| {
                (self.scratch == Some(id) && self.scratch_visible).then(|| Placement { id, rect: self.scratch_rect().unwrap_or_default(), floating: true })
            })
        {
            self.draw_copy_prompt(&mut frame, pl.rect);
        }
        self.draw_palette(&mut frame);
        self.frame = frame;
    }

    /// Draw one pane with its border and title, clipped to `clip`.
    pub(super) fn draw_pane(&self, frame: &mut Frame, pl: &Placement, focused: bool, clip: Rect) {
        let Some(pane) = self.panes.get(&pl.id) else { return };
        let r = pl.rect;
        let border = self.cfg.appearance.border > 0;
        let inner = self.content_rect(r);
        if pl.floating || !border {
            // Clear what's underneath floating panes (borders included).
            let c = r.intersect(&clip);
            frame.fill(c, ' ', Style::default());
        }
        let highlight = self.copy_highlight(pl.id);
        pane.draw(frame, inner, clip, focused, highlight.as_ref().map(|h| &h[..]));
        // Only the focused pane may own the cursor; a pane drawn later must not
        // steal it, and one drawn over it hides it.
        if let Some(cur) = frame.cursor
            && !focused
            && r.contains(cur.x, cur.y)
        {
            frame.cursor = None;
        }
        if !border || r.w < 2 || r.h < 2 {
            return;
        }
        let color = if self.drag_target() == Some(pl.id) {
            self.theme.accent
        } else if focused {
            self.theme.active_border
        } else {
            self.theme.inactive_border
        };
        let style = Style::new(color, crate::frame::Color::Default);
        let clipped = r.intersect(&clip);
        if clipped != r {
            // Partially visible (during animations): draw cell by cell.
            let mut tmp = Frame::new(r.w, r.h);
            tmp.draw_box(Rect::new(0, 0, r.w, r.h), self.box_chars(), style);
            for y in 0..r.h {
                for x in 0..r.w {
                    let (fx, fy) = (r.x + x, r.y + y);
                    let edge = x == 0 || y == 0 || x == r.w - 1 || y == r.h - 1;
                    if edge
                        && clip.contains(fx, fy)
                        && let Some(c) = tmp.get(x, y)
                    {
                        frame.put(fx, fy, c.clone());
                    }
                }
            }
        } else {
            frame.draw_box(r, self.box_chars(), style);
        }

        if self.cfg.appearance.titles && r.w > 6 {
            let mut title = pane.title.clone();
            if self.ws().zoomed && focused {
                title.push_str(" [fullscreen]");
            }
            let max = r.w - 4;
            let text = format!(" {} ", frame::truncate(&title, max.saturating_sub(2)));
            let tcolor = if focused { self.theme.title_active } else { self.theme.title_inactive };
            let tstyle = if focused { Style::new(tcolor, crate::frame::Color::Default).bold() } else { Style::new(tcolor, crate::frame::Color::Default) };
            if clip.contains(r.x + 2, r.y) {
                frame.text(r.x + 2, r.y, &text, tstyle, clip.right().min(r.right() - 1));
            }
            // Scrollback position, right-aligned.
            let off = pane.display_offset();
            if off > 0 {
                let ind = format!(" {off}/{} ", pane.history_len());
                let w = frame::str_width(&ind);
                if r.w > w + 2 {
                    let x = r.right() - 2 - w;
                    frame.text(x, r.y, &ind, Style::new(self.theme.accent, crate::frame::Color::Default), r.right() - 1);
                }
            }
        }
    }

    /// Transient message (errors, notices) on the last row.
    fn draw_status(&self, frame: &mut Frame) {
        let Some((msg, _)) = &self.status else { return };
        let y = frame.h.saturating_sub(1);
        let text = format!(" {} ", frame::truncate(msg, frame.w.saturating_sub(2)));
        let w = frame::str_width(&text);
        let x = frame.w.saturating_sub(w) / 2;
        let style = Style::new(self.theme.mode_fg, self.theme.mode_bg);
        for cx in x..x + w {
            frame.put(cx, y, Cell::styled(' ', style));
        }
        frame.text(x, y, &text, style, frame.w);
    }
}
