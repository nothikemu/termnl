//! Mouse handling: focus, border drags, title drags, scrolling, forwarding.

use alacritty_terminal::term::TermMode;

use super::App;
use crate::frame::Rect;
use crate::input::{MouseButton, MouseEvent, MouseKind};
use crate::keys::{self, Key, KeyEvent, Mods};
use crate::layout::{Dir, Divider, DividerKind, LayoutKind};
use crate::notify::PaneId;
use crate::workspace::Placement;

/// What a held mouse button is doing.
#[derive(Clone, Debug, PartialEq)]
pub enum Drag {
    /// Resizing tiled panes by dragging the border between them.
    Divider(Divider),
    /// Moving a floating pane by its title; offset of the grab point.
    FloatMove { id: PaneId, dx: u16, dy: u16 },
    /// Resizing a floating pane from its right/bottom edge.
    FloatResize { id: PaneId, right: bool, bottom: bool },
    /// Dragging a tiled pane's title: drop on another pane to swap, or on a
    /// workspace in the bar to send it there.
    Title { id: PaneId, over: Option<PaneId> },
    /// Events go to the program in this pane until release.
    Forward { id: PaneId, button: MouseButton },
}

/// What is under the pointer.
enum Hit {
    Divider(Divider),
    Title(Placement),
    FloatEdge(Placement, bool, bool),
    Content(Placement),
    Bar(u16),
    Nothing,
}

impl App {
    /// Escape sequences that set the host terminal's mouse reporting to match the config.
    pub(super) fn host_mouse_modes(&self) -> &'static str {
        if !self.cfg.mouse.enabled {
            "\x1b[?1003l\x1b[?1002l\x1b[?1006l"
        } else if self.cfg.mouse.focus_follows_mouse {
            "\x1b[?1003h\x1b[?1006h"
        } else {
            "\x1b[?1003l\x1b[?1002h\x1b[?1006h"
        }
    }

    /// Visible panes from top to bottom (hit-test order).
    fn stack(&self) -> Vec<Placement> {
        let mut v: Vec<Placement> = Vec::new();
        if self.scratch_visible
            && let (Some(id), Some(rect)) = (self.scratch, self.scratch_rect())
        {
            v.push(Placement { id, rect, floating: true });
        }
        v.extend(self.placements.iter().rev().copied());
        v
    }

    fn pane_at(&self, x: u16, y: u16) -> Option<Placement> {
        self.stack().into_iter().find(|p| p.rect.contains(x, y))
    }

    fn hit(&self, x: u16, y: u16) -> Hit {
        if let Some(bar) = self.bar_rect()
            && bar.contains(x, y)
        {
            return Hit::Bar(x);
        }
        let border = self.cfg.appearance.border > 0;
        let top = self.pane_at(x, y);
        if let Some(p) = top
            && p.floating
        {
            let r = p.rect;
            if border && y == r.y && x > r.x && x + 1 < r.right() {
                return Hit::Title(p);
            }
            let right = border && x + 1 == r.right();
            let bottom = border && y + 1 == r.bottom();
            if right || bottom {
                return Hit::FloatEdge(p, right, bottom);
            }
            return Hit::Content(p);
        }
        // Tiled: borders between panes resize; the top border is the title bar.
        let titles = border && self.cfg.appearance.titles;
        for d in &self.dividers {
            if !d.hit.contains(x, y) {
                continue;
            }
            // For a horizontal border line, the lower pane's top row is its title.
            if d.dir == Dir::Vertical && titles && y + 1 == d.hit.bottom() && d.hit.h > 1 {
                continue;
            }
            return Hit::Divider(d.clone());
        }
        match top {
            Some(p) if border && y == p.rect.y && x > p.rect.x && x + 1 < p.rect.right() => Hit::Title(p),
            Some(p) => Hit::Content(p),
            None => Hit::Nothing,
        }
    }

    pub(super) fn handle_mouse(&mut self, ev: MouseEvent) {
        if !self.cfg.mouse.enabled {
            return;
        }
        if self.handle_overlay_mouse(ev) {
            return;
        }
        match ev.kind {
            MouseKind::Press(button) => self.mouse_press(ev, button),
            MouseKind::Drag(_) => self.mouse_drag(ev),
            MouseKind::Release(_) => self.mouse_release(ev),
            MouseKind::Move => {
                if self.cfg.mouse.focus_follows_mouse
                    && self.drag.is_none()
                    && let Some(p) = self.pane_at(ev.x, ev.y)
                    && Some(p.id) != self.focused()
                    && !(self.scratch_visible && Some(p.id) != self.scratch)
                {
                    self.focus_pane(p.id);
                }
            }
            MouseKind::ScrollUp | MouseKind::ScrollDown | MouseKind::ScrollLeft | MouseKind::ScrollRight => self.mouse_scroll(ev),
        }
    }

    fn mouse_press(&mut self, ev: MouseEvent, button: MouseButton) {
        let hit = self.hit(ev.x, ev.y);
        if button != MouseButton::Left {
            // Other buttons only matter to programs.
            if let Hit::Content(p) = hit {
                self.focus_pane(p.id);
                if self.forward_mouse(p, ev, false) {
                    self.drag = Some(Drag::Forward { id: p.id, button });
                }
            }
            return;
        }
        match hit {
            Hit::Bar(x) => self.bar_click(x),
            Hit::Divider(d) => {
                if self.cfg.mouse.drag_resize {
                    self.drag = Some(Drag::Divider(d));
                }
            }
            Hit::Title(p) => {
                self.focus_pane(p.id);
                if !self.cfg.mouse.drag_move {
                    return;
                }
                if p.floating && Some(p.id) != self.scratch {
                    self.drag = Some(Drag::FloatMove { id: p.id, dx: ev.x - p.rect.x, dy: ev.y - p.rect.y });
                } else if !p.floating {
                    self.drag = Some(Drag::Title { id: p.id, over: None });
                }
            }
            Hit::FloatEdge(p, right, bottom) => {
                self.focus_pane(p.id);
                if self.cfg.mouse.drag_resize && Some(p.id) != self.scratch {
                    self.drag = Some(Drag::FloatResize { id: p.id, right, bottom });
                }
            }
            Hit::Content(p) => {
                self.focus_pane(p.id);
                if self.forward_mouse(p, ev, false) {
                    self.drag = Some(Drag::Forward { id: p.id, button });
                }
            }
            Hit::Nothing => {}
        }
    }

    fn mouse_drag(&mut self, ev: MouseEvent) {
        let area = self.work_area();
        let (gi, go) = self.gaps();
        let Some(drag) = self.drag.clone() else { return };
        match drag {
            Drag::Divider(d) => {
                let pos = match d.dir {
                    Dir::Horizontal => ev.x,
                    Dir::Vertical => ev.y,
                };
                let ws = &mut self.workspaces[self.active];
                match &d.kind {
                    DividerKind::Split(path) => ws.tree.set_split_at(path, pos, d.area, gi),
                    DividerKind::MasterRatio => {
                        let avail = d.area.w.saturating_sub(gi).max(1) as f32;
                        ws.master_ratio = ((pos.saturating_sub(d.area.x) as f32 + 1.0) / avail).clamp(0.1, 0.9);
                    }
                }
                let _ = go;
                self.anim_reason = super::AnimReason::None;
                self.relayout();
            }
            Drag::FloatMove { id, dx, dy } => {
                let (x, y) = (ev.x as i32 - dx as i32, ev.y as i32 - dy as i32);
                self.ws_mut().move_float(id, x, y, area);
                self.anim_reason = super::AnimReason::None;
                self.relayout();
            }
            Drag::FloatResize { id, right, bottom } => {
                if let Some(f) = self.ws().floating.iter().find(|f| f.id == id) {
                    let mut r = f.rect;
                    if right {
                        r.w = (ev.x + 1).saturating_sub(r.x).max(8);
                    }
                    if bottom {
                        r.h = (ev.y + 1).saturating_sub(r.y).max(3);
                    }
                    self.ws_mut().set_float_rect(id, r, area);
                    self.anim_reason = super::AnimReason::None;
                    self.relayout();
                }
            }
            Drag::Title { id, .. } => {
                let over = self.pane_at(ev.x, ev.y).filter(|p| !p.floating && p.id != id).map(|p| p.id);
                self.drag = Some(Drag::Title { id, over });
                self.dirty = true;
            }
            Drag::Forward { id, .. } => {
                if let Some(p) = self.placement_of(id) {
                    let mode = self.panes.get(&id).map(|p| p.mode()).unwrap_or(TermMode::empty());
                    if mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) {
                        self.forward_mouse(p, ev, false);
                    }
                }
            }
        }
    }

    fn mouse_release(&mut self, ev: MouseEvent) {
        let Some(drag) = self.drag.take() else { return };
        match drag {
            Drag::Title { id, .. } => {
                if let Some(bar) = self.bar_rect()
                    && bar.contains(ev.x, ev.y)
                {
                    if let Some(ws) = self.bar_workspace_at(ev.x) {
                        self.ws_mut().focus(id);
                        let _ = self.execute(crate::command::Command::SendTo(ws + 1));
                    }
                } else if let Some(target) = self.pane_at(ev.x, ev.y).filter(|p| !p.floating && p.id != id) {
                    self.ws_mut().tree.swap(id, target.id);
                    self.relayout();
                }
                self.dirty = true;
            }
            Drag::Forward { id, .. } => {
                if let Some(p) = self.placement_of(id) {
                    self.forward_mouse(p, ev, true);
                }
            }
            _ => self.dirty = true,
        }
    }

    fn mouse_scroll(&mut self, ev: MouseEvent) {
        let Some(p) = self.pane_at(ev.x, ev.y) else { return };
        let inner = self.content_rect(p.rect);
        if !inner.contains(ev.x, ev.y) {
            return;
        }
        if self.forward_mouse(p, ev, false) {
            return;
        }
        let lines = self.cfg.mouse.scroll_lines.max(1) as i32;
        let up = ev.kind == MouseKind::ScrollUp;
        if !matches!(ev.kind, MouseKind::ScrollUp | MouseKind::ScrollDown) {
            return;
        }
        let Some(pane) = self.panes.get_mut(&p.id) else { return };
        let mode = pane.mode();
        if mode.contains(TermMode::ALT_SCREEN) && mode.contains(TermMode::ALTERNATE_SCROLL) {
            // Full-screen programs without mouse support get arrow keys (like less).
            let key = KeyEvent::plain(if up { Key::Up } else { Key::Down });
            let bytes = keys::encode(&key, mode.contains(TermMode::APP_CURSOR));
            for _ in 0..lines {
                pane.write(&bytes);
            }
        } else {
            pane.scroll(if up { lines } else { -lines });
        }
        self.dirty = true;
    }

    fn placement_of(&self, id: PaneId) -> Option<Placement> {
        self.stack().into_iter().find(|p| p.id == id)
    }

    pub(super) fn focus_pane(&mut self, id: PaneId) {
        if Some(id) == self.scratch {
            return;
        }
        self.hide_scratch();
        self.ws_mut().focus(id);
        if self.ws().layout == LayoutKind::Monocle {
            self.relayout();
        }
        self.dirty = true;
    }

    /// Send a mouse event to the program in `p` if it asked for mouse
    /// reporting. Returns true when the event was consumed.
    fn forward_mouse(&mut self, p: Placement, ev: MouseEvent, release: bool) -> bool {
        if !self.cfg.mouse.forward_to_apps || ev.mods.contains(Mods::SHIFT) {
            return false;
        }
        let inner = self.content_rect(p.rect);
        let Some(pane) = self.panes.get_mut(&p.id) else { return false };
        let mode = pane.mode();
        if !mode.intersects(TermMode::MOUSE_MODE) {
            return false;
        }
        let x = ev.x.clamp(inner.x, inner.right().saturating_sub(1)) - inner.x;
        let y = ev.y.clamp(inner.y, inner.bottom().saturating_sub(1)) - inner.y;
        if let Some(bytes) = encode_mouse(mode, ev, x, y, release) {
            pane.write(&bytes);
        }
        true
    }

    pub(super) fn drag_target(&self) -> Option<PaneId> {
        match &self.drag {
            Some(Drag::Title { over, .. }) => *over,
            _ => None,
        }
    }

    fn handle_overlay_mouse(&mut self, ev: MouseEvent) -> bool {
        self.palette_mouse(ev)
    }

    pub(super) fn bar_rect(&self) -> Option<Rect> {
        if !self.cfg.bar.enabled || self.rows < 3 {
            return None;
        }
        let y = if self.cfg.bar.position == "bottom" { self.rows - 1 } else { 0 };
        Some(Rect::new(0, y, self.cols, 1))
    }
}

/// Encode a mouse event for a program (SGR when it asked for it, else X10).
/// `x`, `y` are 0-based and relative to the pane's content.
pub fn encode_mouse(mode: TermMode, ev: MouseEvent, x: u16, y: u16, release: bool) -> Option<Vec<u8>> {
    let mut code: u8 = match ev.kind {
        MouseKind::Press(b) | MouseKind::Release(b) | MouseKind::Drag(b) => match b {
            MouseButton::Left => 0,
            MouseButton::Middle => 1,
            MouseButton::Right => 2,
        },
        MouseKind::Move => 3,
        MouseKind::ScrollUp => 64,
        MouseKind::ScrollDown => 65,
        MouseKind::ScrollLeft => 66,
        MouseKind::ScrollRight => 67,
    };
    if matches!(ev.kind, MouseKind::Drag(_) | MouseKind::Move) {
        code += 32;
    }
    if ev.mods.contains(Mods::ALT) {
        code += 8;
    }
    if ev.mods.contains(Mods::CTRL) {
        code += 16;
    }
    let release = release || matches!(ev.kind, MouseKind::Release(_));
    if mode.contains(TermMode::SGR_MOUSE) {
        return Some(format!("\x1b[<{};{};{}{}", code, x + 1, y + 1, if release { 'm' } else { 'M' }).into_bytes());
    }
    // X10/normal encoding: releases are button 3, coordinates offset by 32.
    if release {
        code = (code & !3) | 3;
    }
    if x > 222 || y > 222 {
        return None;
    }
    Some(vec![0x1b, b'[', b'M', 32 + code, 33 + x as u8, 33 + y as u8])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(kind: MouseKind) -> MouseEvent {
        MouseEvent { kind, x: 0, y: 0, mods: Mods::NONE }
    }

    #[test]
    fn sgr_encoding() {
        let m = TermMode::SGR_MOUSE | TermMode::MOUSE_REPORT_CLICK;
        assert_eq!(encode_mouse(m, ev(MouseKind::Press(MouseButton::Left)), 4, 2, false).unwrap(), b"\x1b[<0;5;3M");
        assert_eq!(encode_mouse(m, ev(MouseKind::Release(MouseButton::Left)), 4, 2, true).unwrap(), b"\x1b[<0;5;3m");
        assert_eq!(encode_mouse(m, ev(MouseKind::Drag(MouseButton::Right)), 0, 0, false).unwrap(), b"\x1b[<34;1;1M");
        assert_eq!(encode_mouse(m, ev(MouseKind::ScrollDown), 0, 0, false).unwrap(), b"\x1b[<65;1;1M");
    }

    #[test]
    fn x10_encoding() {
        let m = TermMode::MOUSE_REPORT_CLICK;
        assert_eq!(encode_mouse(m, ev(MouseKind::Press(MouseButton::Left)), 0, 0, false).unwrap(), b"\x1b[M !!");
        assert_eq!(encode_mouse(m, ev(MouseKind::Release(MouseButton::Left)), 1, 1, true).unwrap(), b"\x1b[M#\"\"");
        assert!(encode_mouse(m, ev(MouseKind::Press(MouseButton::Left)), 300, 0, false).is_none());
    }
}
