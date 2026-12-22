//! The fuzzy command palette (`mod+p`).

use super::App;
use crate::command::{COMMANDS, Command};
use crate::frame::{self, Cell, Frame, Rect, Style};
use crate::input::{MouseEvent, MouseKind};
use crate::keys::{Key, KeyEvent, Mods};
use crate::layout::LayoutKind;
use crate::util;

#[derive(Clone, Debug)]
pub struct Item {
    pub label: String,
    /// The command line run when chosen.
    pub command: String,
    /// Key binding shown on the right.
    pub hint: String,
}

#[derive(Debug, Default)]
pub struct Palette {
    pub query: String,
    pub selected: usize,
    pub items: Vec<Item>,
    /// Indices into `items` with match positions, best first.
    pub matches: Vec<(usize, Vec<usize>)>,
    pub scroll: usize,
    /// Rows of the list on screen, for mouse hits.
    pub list_rect: Rect,
    pub box_rect: Rect,
}

impl Palette {
    fn refilter(&mut self) {
        let mut scored: Vec<(i32, usize, Vec<usize>)> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, it)| util::fuzzy(&self.query, &it.label).map(|(s, pos)| (s, i, pos)))
            .collect();
        if !self.query.is_empty() {
            scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        }
        self.matches = scored.into_iter().map(|(_, i, p)| (i, p)).collect();
        self.selected = 0;
        self.scroll = 0;
    }

    fn chosen(&self) -> Option<&Item> {
        self.matches.get(self.selected).map(|(i, _)| &self.items[*i])
    }
}

impl App {
    fn palette_items(&self) -> Vec<Item> {
        let mut items = Vec::new();
        let mut push = |label: String, command: String, this: &App| {
            let hint = Command::parse(&command).map(|c| this.key_hint(&c)).unwrap_or_default();
            items.push(Item { label, command, hint });
        };
        // Panes first: jumping to a pane by name is the most common use.
        for (wi, ws) in self.workspaces.iter().enumerate() {
            for id in ws.panes() {
                if let Some(p) = self.panes.get(&id) {
                    push(format!("go to pane: {} (workspace {})", p.title, ws.name), format!("focus-pane {id}"), self);
                }
            }
            let _ = wi;
        }
        for (name, args, desc) in COMMANDS {
            if args.is_empty() {
                push(format!("{name}: {desc}"), name.to_string(), self);
            }
        }
        for dir in ["left", "right", "up", "down"] {
            push(format!("focus {dir}"), format!("focus {dir}"), self);
            push(format!("move {dir}"), format!("move {dir}"), self);
        }
        for kind in LayoutKind::ALL {
            push(format!("layout {}", kind.name()), format!("layout {}", kind.name()), self);
        }
        for (i, ws) in self.workspaces.iter().enumerate() {
            push(format!("workspace {} ({})", i + 1, ws.name), format!("workspace {}", i + 1), self);
        }
        for (i, _) in self.workspaces.iter().enumerate() {
            push(format!("send pane to workspace {}", i + 1), format!("send {}", i + 1), self);
        }
        for (name, _) in crate::theme::BUILTIN {
            push(format!("theme {name}"), format!("theme {name}"), self);
        }
        push("split horizontally (side by side)".into(), "new-pane h".into(), self);
        push("split vertically (stacked)".into(), "new-pane v".into(), self);
        push("master inc".into(), "master inc".into(), self);
        push("master dec".into(), "master dec".into(), self);
        items
    }

    pub(super) fn open_palette(&mut self) {
        let mut p = Palette { items: self.palette_items(), ..Palette::default() };
        p.refilter();
        self.palette = Some(p);
        self.dirty = true;
    }

    /// Keys while the palette is open. Always consumes the key.
    pub(super) fn palette_key(&mut self, k: KeyEvent) {
        let Some(p) = self.palette.as_mut() else { return };
        let ctrl = k.mods.contains(Mods::CTRL);
        match k.key {
            Key::Esc => self.palette = None,
            Key::Char('g' | 'c') if ctrl => self.palette = None,
            Key::Enter => {
                let line = p.chosen().map(|i| i.command.clone()).unwrap_or_else(|| p.query.trim().to_string());
                self.palette = None;
                if !line.is_empty() {
                    match Command::parse(&line) {
                        Ok(c) => {
                            if let Some(out) = self.run(c) {
                                self.set_status(out.lines().next().unwrap_or("").to_string());
                            }
                        }
                        Err(e) => self.set_status(format!("{line}: {e}")),
                    }
                }
            }
            Key::Up => p.selected = p.selected.saturating_sub(1),
            Key::Char('p' | 'k') if ctrl => p.selected = p.selected.saturating_sub(1),
            Key::Down | Key::Tab => p.selected = (p.selected + 1).min(p.matches.len().saturating_sub(1)),
            Key::Char('n' | 'j') if ctrl => p.selected = (p.selected + 1).min(p.matches.len().saturating_sub(1)),
            Key::PageUp => p.selected = p.selected.saturating_sub(8),
            Key::PageDown => p.selected = (p.selected + 8).min(p.matches.len().saturating_sub(1)),
            Key::Backspace => {
                p.query.pop();
                p.refilter();
            }
            Key::Char('u') if ctrl => {
                p.query.clear();
                p.refilter();
            }
            Key::Char('w') if ctrl => {
                let trimmed = p.query.trim_end();
                let cut = trimmed.rfind(' ').map_or(0, |i| i + 1);
                p.query.truncate(cut);
                p.refilter();
            }
            Key::Char(c) if !ctrl && !k.mods.contains(Mods::ALT) => {
                let c = if k.mods.contains(Mods::SHIFT) { c.to_ascii_uppercase() } else { c };
                p.query.push(c);
                p.refilter();
            }
            _ => {}
        }
        self.dirty = true;
    }

    pub(super) fn palette_paste(&mut self, data: &[u8]) {
        if let Some(p) = self.palette.as_mut() {
            let text = String::from_utf8_lossy(data);
            p.query.push_str(text.lines().next().unwrap_or(""));
            p.refilter();
            self.dirty = true;
        }
    }

    /// Mouse while the palette is open. Returns true when consumed.
    pub(super) fn palette_mouse(&mut self, ev: MouseEvent) -> bool {
        let Some(p) = self.palette.as_mut() else { return false };
        match ev.kind {
            MouseKind::Press(_) => {
                if p.list_rect.contains(ev.x, ev.y) {
                    p.selected = p.scroll + (ev.y - p.list_rect.y) as usize;
                    self.palette_key(KeyEvent::plain(Key::Enter));
                } else if !p.box_rect.contains(ev.x, ev.y) {
                    self.palette = None;
                }
            }
            MouseKind::ScrollUp => p.selected = p.selected.saturating_sub(1),
            MouseKind::ScrollDown => p.selected = (p.selected + 1).min(p.matches.len().saturating_sub(1)),
            _ => {}
        }
        self.dirty = true;
        true
    }

    pub(super) fn draw_palette(&mut self, frame: &mut Frame) {
        let theme = self.theme.clone();
        let Some(p) = self.palette.as_mut() else { return };
        let area = frame.area();
        let w = area.w.saturating_sub(4).min(72);
        if w < 20 || area.h < 6 {
            return;
        }
        let list_h = (p.matches.len().max(1) as u16).min(12).min(area.h.saturating_sub(6));
        let h = list_h + 4;
        let x = (area.w - w) / 2;
        let y = (area.h / 5).min(area.h - h);
        let r = Rect::new(x, y, w, h);
        p.box_rect = r;
        let base = Style::new(theme.palette_fg, theme.palette_bg);
        frame.fill(r, ' ', base);
        frame.draw_box(r, &frame::ROUNDED, Style::new(theme.accent, theme.palette_bg));
        frame.text(x + 2, y, " command palette ", Style::new(theme.accent, theme.palette_bg).bold(), r.right() - 1);

        // Query line.
        let prompt = format!("> {}", p.query);
        let end = frame.text(x + 2, y + 1, &prompt, base.bold(), r.right() - 2);
        frame.cursor = Some(crate::frame::Cursor { x: end.min(r.right() - 2), y: y + 1, shape: crate::frame::CursorShape::Bar, blink: true });
        let count = format!("{}/{}", p.matches.len(), p.items.len());
        let cw = frame::str_width(&count);
        if w > cw + 4 {
            frame.text(r.right() - 2 - cw, y + 1, &count, Style::new(theme.workspace_empty_fg, theme.palette_bg), r.right() - 1);
        }
        for cx in x + 1..r.right() - 1 {
            frame.put(cx, y + 2, Cell::styled('─', Style::new(theme.inactive_border, theme.palette_bg)));
        }

        // Keep the selection visible.
        let rows = list_h as usize;
        if p.selected < p.scroll {
            p.scroll = p.selected;
        } else if p.selected >= p.scroll + rows {
            p.scroll = p.selected + 1 - rows;
        }
        p.list_rect = Rect::new(x + 1, y + 3, w - 2, list_h);
        if p.matches.is_empty() {
            let msg = if p.query.trim().is_empty() { "no commands" } else { "no match: Enter runs it as a command" };
            frame.text(x + 2, y + 3, msg, Style::new(theme.workspace_empty_fg, theme.palette_bg), r.right() - 1);
        }
        for (row, (idx, positions)) in p.matches.iter().enumerate().skip(p.scroll).take(rows) {
            let item = &p.items[*idx];
            let ry = y + 3 + (row - p.scroll) as u16;
            let selected = row == p.selected;
            let bg = if selected { theme.palette_selected_bg } else { theme.palette_bg };
            let line = Style::new(theme.palette_fg, bg);
            for cx in x + 1..r.right() - 1 {
                frame.put(cx, ry, Cell::styled(' ', line));
            }
            let hint_w = frame::str_width(&item.hint);
            let label_max = (w - 4).saturating_sub(if hint_w > 0 { hint_w + 2 } else { 0 });
            let label = frame::truncate(&item.label, label_max);
            let mut cx = x + 2;
            for (ci, ch) in label.chars().enumerate() {
                let style = if positions.contains(&ci) { Style::new(theme.palette_match, bg).bold() } else { line };
                cx = frame.text(cx, ry, &ch.to_string(), style, x + 2 + label_max);
            }
            if hint_w > 0 {
                frame.text(r.right() - 2 - hint_w, ry, &item.hint, Style::new(theme.workspace_empty_fg, bg), r.right() - 1);
            }
        }
    }
}
