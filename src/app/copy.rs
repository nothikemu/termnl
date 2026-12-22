//! Copy mode: vim-style movement through scrollback, selection, yank, search.

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Boundary, Column, Direction as ADir, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::search::RegexSearch;
use alacritty_terminal::vi_mode::ViMotion;

use super::{App, osc52};
use crate::frame::{self, Frame, Rect, Style};
use crate::keys::{Key, KeyEvent, Mods};
use crate::notify::PaneId;

#[derive(Debug, Default)]
pub struct CopyMode {
    pub pane: PaneId,
    /// Search being typed: (text, forward).
    pub prompt: Option<(String, bool)>,
    /// Last search, for n / N.
    pub last: Option<(String, bool)>,
    /// Current search match, highlighted.
    pub matched: Option<(Point, Point)>,
    /// Waiting for the second `g` of `gg`.
    pending_g: bool,
}

impl App {
    pub(super) fn enter_copy_mode(&mut self, search: bool) -> Result<(), String> {
        let id = self.focused().ok_or("no pane for copy mode")?;
        let pane = self.panes.get_mut(&id).ok_or("no pane for copy mode")?;
        if !pane.term.mode().contains(TermMode::VI) {
            pane.term.toggle_vi_mode();
        }
        pane.dirty = true;
        self.copy = Some(CopyMode { pane: id, prompt: search.then(|| (String::new(), false)), ..CopyMode::default() });
        self.dirty = true;
        Ok(())
    }

    pub(super) fn exit_copy_mode(&mut self) {
        if let Some(c) = self.copy.take()
            && let Some(p) = self.panes.get_mut(&c.pane)
        {
            if p.term.mode().contains(TermMode::VI) {
                p.term.toggle_vi_mode();
            }
            p.term.selection = None;
            p.term.scroll_display(Scroll::Bottom);
            p.dirty = true;
        }
        self.dirty = true;
    }

    /// Keys in copy mode. Always consumes the key.
    pub(super) fn copy_key(&mut self, k: KeyEvent) {
        let Some(mut c) = self.copy.take() else { return };
        if !self.panes.contains_key(&c.pane) {
            self.dirty = true;
            return;
        }
        let keep = if c.prompt.is_some() { self.copy_prompt_key(&mut c, k) } else { self.copy_motion_key(&mut c, k) };
        if keep {
            self.copy = Some(c);
        } else {
            self.copy = Some(c);
            self.exit_copy_mode();
        }
        self.dirty = true;
    }

    fn copy_prompt_key(&mut self, c: &mut CopyMode, k: KeyEvent) -> bool {
        let Some((text, forward)) = c.prompt.as_mut() else { return true };
        match k.key {
            Key::Esc => c.prompt = None,
            Key::Enter => {
                let (pattern, fwd) = (text.clone(), *forward);
                c.prompt = None;
                if !pattern.is_empty() {
                    c.last = Some((pattern.clone(), fwd));
                    self.copy_search(c, &pattern, fwd);
                }
            }
            Key::Backspace => {
                if text.pop().is_none() {
                    c.prompt = None;
                }
            }
            Key::Char(ch) if !k.mods.contains(Mods::CTRL) && !k.mods.contains(Mods::ALT) => {
                text.push(if k.mods.contains(Mods::SHIFT) { ch.to_ascii_uppercase() } else { ch });
            }
            _ => {}
        }
        true
    }

    /// Returns false to leave copy mode.
    fn copy_motion_key(&mut self, c: &mut CopyMode, k: KeyEvent) -> bool {
        let ctrl = k.mods.contains(Mods::CTRL);
        let shift = k.mods.contains(Mods::SHIFT);
        let was_g = std::mem::take(&mut c.pending_g);
        let Some(pane) = self.panes.get_mut(&c.pane) else { return false };
        let rows = pane.rows as i32;
        let term = &mut pane.term;
        pane.dirty = true;

        let motion = match (k.key, ctrl, shift) {
            (Key::Char('h') | Key::Left, false, false) => Some(ViMotion::Left),
            (Key::Char('j') | Key::Down, false, false) => Some(ViMotion::Down),
            (Key::Char('k') | Key::Up, false, false) => Some(ViMotion::Up),
            (Key::Char('l') | Key::Right, false, false) => Some(ViMotion::Right),
            (Key::Char('w'), false, false) => Some(ViMotion::SemanticRight),
            (Key::Char('b'), false, false) => Some(ViMotion::SemanticLeft),
            (Key::Char('e'), false, false) => Some(ViMotion::SemanticRightEnd),
            (Key::Char('w'), false, true) => Some(ViMotion::WordRight),
            (Key::Char('b'), false, true) => Some(ViMotion::WordLeft),
            (Key::Char('e'), false, true) => Some(ViMotion::WordRightEnd),
            (Key::Char('0') | Key::Home, false, _) => Some(ViMotion::First),
            (Key::Char('^'), false, _) => Some(ViMotion::FirstOccupied),
            (Key::Char('$') | Key::End, false, _) => Some(ViMotion::Last),
            (Key::Char('h'), false, true) => Some(ViMotion::High),
            (Key::Char('m'), false, true) => Some(ViMotion::Middle),
            (Key::Char('l'), false, true) => Some(ViMotion::Low),
            (Key::Char('{'), false, _) => Some(ViMotion::ParagraphUp),
            (Key::Char('}'), false, _) => Some(ViMotion::ParagraphDown),
            (Key::Char('%'), false, _) => Some(ViMotion::Bracket),
            _ => None,
        };
        if let Some(m) = motion {
            term.vi_motion(m);
            return true;
        }

        let scroll = |term: &mut alacritty_terminal::Term<crate::pane::Listener>, lines: i32| {
            term.scroll_display(Scroll::Delta(lines));
            let cursor = term.vi_mode_cursor.scroll(term, lines);
            term.vi_goto_point(cursor.point);
        };
        match (k.key, ctrl, shift) {
            (Key::Char('g'), false, false) => {
                if was_g {
                    let top = Point::new(term.topmost_line(), Column(0));
                    term.scroll_display(Scroll::Top);
                    term.vi_goto_point(top);
                } else {
                    c.pending_g = true;
                }
            }
            (Key::Char('g'), false, true) => {
                let bottom = Point::new(term.bottommost_line(), Column(0));
                term.scroll_display(Scroll::Bottom);
                term.vi_goto_point(bottom);
            }
            (Key::Char('u'), true, _) => scroll(term, rows / 2),
            (Key::Char('d'), true, _) => scroll(term, -(rows / 2)),
            (Key::Char('b'), true, _) | (Key::PageUp, _, _) => scroll(term, rows - 1),
            (Key::Char('f'), true, _) | (Key::PageDown, _, _) => scroll(term, -(rows - 1)),
            (Key::Char('y'), true, _) => scroll(term, 1),
            (Key::Char('e'), true, _) => scroll(term, -1),
            (Key::Char('v'), false, false) => toggle_selection(term, SelectionType::Simple),
            (Key::Char('v'), false, true) => toggle_selection(term, SelectionType::Lines),
            (Key::Char('v'), true, _) => toggle_selection(term, SelectionType::Block),
            (Key::Char('y'), false, false) | (Key::Enter, _, _) => {
                let text = term.selection_to_string().filter(|s| !s.is_empty());
                match text {
                    Some(t) => {
                        self.out.extend_from_slice(osc52(&t).as_bytes());
                        let n = t.chars().count();
                        self.set_status(format!("copied {n} character{}", if n == 1 { "" } else { "s" }));
                        return false;
                    }
                    None => self.set_status("nothing selected (press v to start a selection)"),
                }
            }
            (Key::Char('/'), false, _) => c.prompt = Some((String::new(), true)),
            (Key::Char('?'), false, _) => c.prompt = Some((String::new(), false)),
            (Key::Char('n'), false, false) => {
                if let Some((p, fwd)) = c.last.clone() {
                    self.copy_search(c, &p, fwd);
                }
            }
            (Key::Char('n'), false, true) => {
                if let Some((p, fwd)) = c.last.clone() {
                    self.copy_search(c, &p, !fwd);
                }
            }
            (Key::Esc, _, _) => {
                if term.selection.take().is_none() && c.matched.take().is_none() {
                    return false;
                }
            }
            (Key::Char('q'), false, false) => return false,
            (Key::Char('c' | 'g'), true, _) => return false,
            _ => {}
        }
        true
    }

    fn copy_search(&mut self, c: &mut CopyMode, pattern: &str, forward: bool) {
        let Some(pane) = self.panes.get_mut(&c.pane) else { return };
        let mut regex = match RegexSearch::new(pattern) {
            Ok(r) => r,
            Err(_) => {
                self.set_status(format!("`{pattern}` is not a valid search pattern"));
                return;
            }
        };
        let term = &mut pane.term;
        let cursor = term.vi_mode_cursor.point;
        let (dir, origin) = if forward {
            (ADir::Right, cursor.add(term, Boundary::None, 1))
        } else {
            (ADir::Left, cursor.sub(term, Boundary::None, 1))
        };
        match term.search_next(&mut regex, origin, dir, Side::Left, None) {
            Some(m) => {
                let (start, end) = (*m.start(), *m.end());
                term.scroll_to_point(start);
                term.vi_goto_point(start);
                c.matched = Some((start, end));
                pane.dirty = true;
            }
            None => {
                c.matched = None;
                self.set_status(format!("no match for `{pattern}`"));
            }
        }
    }

    /// Search highlight for drawing.
    pub(super) fn copy_highlight(&self, id: PaneId) -> Option<[(Point, Point); 1]> {
        let c = self.copy.as_ref().filter(|c| c.pane == id)?;
        c.matched.map(|m| [m])
    }

    /// Draw the search prompt and a hint line on the copy-mode pane's bottom border.
    pub(super) fn draw_copy_prompt(&self, frame: &mut Frame, r: Rect) {
        let Some(c) = &self.copy else { return };
        let t = &self.theme;
        let text = match &c.prompt {
            Some((q, fwd)) => format!(" {}{}▏", if *fwd { '/' } else { '?' }, q),
            None => " copy: v select · y yank · / search · q quit ".to_string(),
        };
        let y = r.bottom().saturating_sub(1);
        let max = r.w.saturating_sub(4);
        let text = frame::truncate(&text, max);
        frame.text(r.x + 2, y, &text, Style::new(t.mode_fg, t.mode_bg), r.right().saturating_sub(1));
    }
}

fn toggle_selection(term: &mut alacritty_terminal::Term<crate::pane::Listener>, ty: SelectionType) {
    match &term.selection {
        Some(s) if s.ty == ty => term.selection = None,
        Some(_) => {
            if let Some(s) = term.selection.as_mut() {
                s.ty = ty;
            }
        }
        None => {
            let point = term.vi_mode_cursor.point;
            let mut sel = Selection::new(ty, point, Side::Left);
            sel.update(point, Side::Right);
            term.selection = Some(sel);
        }
    }
}
