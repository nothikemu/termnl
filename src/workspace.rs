//! A workspace: a layout, a tiling tree, floating panes and focus history.

use crate::frame::Rect;
use crate::layout::{self, Layout, LayoutKind, Params, SplitHint, Tree};
use crate::notify::PaneId;

#[derive(Clone, Debug, PartialEq)]
pub struct Float {
    pub id: PaneId,
    pub rect: Rect,
}

/// A pane's on-screen box for one frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub id: PaneId,
    pub rect: Rect,
    pub floating: bool,
}

#[derive(Clone, Debug)]
pub struct Workspace {
    pub index: usize,
    pub name: String,
    pub layout: LayoutKind,
    pub tree: Tree,
    /// Floating panes, bottom to top.
    pub floating: Vec<Float>,
    pub focused: Option<PaneId>,
    /// Fullscreen the focused pane.
    pub zoomed: bool,
    pub master_ratio: f32,
    pub master_count: usize,
    /// Most recently focused last.
    history: Vec<PaneId>,
}

impl Workspace {
    pub fn new(index: usize, name: String, layout: LayoutKind) -> Workspace {
        Workspace {
            index,
            name,
            layout,
            tree: Tree::new(),
            floating: Vec::new(),
            focused: None,
            zoomed: false,
            master_ratio: 0.55,
            master_count: 1,
            history: Vec::new(),
        }
    }

    /// All panes: tiled in leaf order, then floating bottom to top.
    pub fn panes(&self) -> Vec<PaneId> {
        let mut v = self.tree.leaves();
        v.extend(self.floating.iter().map(|f| f.id));
        v
    }

    pub fn is_empty(&self) -> bool {
        self.tree.is_empty() && self.floating.is_empty()
    }

    pub fn contains(&self, id: PaneId) -> bool {
        self.tree.contains(id) || self.is_floating(id)
    }

    pub fn is_floating(&self, id: PaneId) -> bool {
        self.floating.iter().any(|f| f.id == id)
    }

    pub fn focus(&mut self, id: PaneId) {
        if !self.contains(id) {
            return;
        }
        self.focused = Some(id);
        self.history.retain(|x| *x != id);
        self.history.push(id);
        // Raise floating panes on focus.
        if let Some(i) = self.floating.iter().position(|f| f.id == id) {
            let f = self.floating.remove(i);
            self.floating.push(f);
        }
    }

    pub fn params(&self, gaps_in: u16, gaps_out: u16) -> Params {
        Params { gaps_in, gaps_out, master_ratio: self.master_ratio, master_count: self.master_count, focused: self.focused }
    }

    pub fn tiled_layout(&self, area: Rect, gaps_in: u16, gaps_out: u16) -> Layout {
        layout::compute(self.layout, &self.tree, area, &self.params(gaps_in, gaps_out))
    }

    /// Where every visible pane goes, in draw order (bottom first).
    pub fn placements(&self, area: Rect, gaps_in: u16, gaps_out: u16) -> (Vec<Placement>, Layout) {
        if self.zoomed
            && let Some(f) = self.focused
        {
            let rect = area.inset(gaps_out);
            return (vec![Placement { id: f, rect, floating: self.is_floating(f) }], Layout::default());
        }
        let lay = self.tiled_layout(area, gaps_in, gaps_out);
        let mut out: Vec<Placement> = lay.tiles.iter().map(|(id, rect)| Placement { id: *id, rect: *rect, floating: false }).collect();
        for f in &self.floating {
            out.push(Placement { id: f.id, rect: clamp_into(f.rect, area), floating: true });
        }
        (out, lay)
    }

    /// Add a tiled pane next to the focused one.
    pub fn add_tiled(&mut self, id: PaneId, hint: SplitHint, area: Rect, gaps_in: u16, gaps_out: u16) {
        let target = self.focused.filter(|f| self.tree.contains(*f));
        let target_area = target
            .and_then(|t| self.tiled_layout(area, gaps_in, gaps_out).rect_of(t))
            .unwrap_or(area);
        self.tree.insert(target, id, hint, target_area);
        self.zoomed = false;
        self.focus(id);
    }

    pub fn add_floating(&mut self, id: PaneId, rect: Rect) {
        self.floating.push(Float { id, rect });
        self.zoomed = false;
        self.focus(id);
    }

    /// Remove a pane, moving focus to the previously focused one.
    pub fn remove(&mut self, id: PaneId) -> bool {
        let removed = self.tree.remove(id) || {
            let before = self.floating.len();
            self.floating.retain(|f| f.id != id);
            before != self.floating.len()
        };
        if !removed {
            return false;
        }
        self.history.retain(|x| *x != id);
        if self.focused == Some(id) {
            self.focused = self.history.last().copied().or_else(|| self.panes().last().copied());
            if let Some(f) = self.focused {
                self.focus(f);
            }
        }
        if self.is_empty() {
            self.zoomed = false;
        }
        true
    }

    /// Toggle the pane between tiled and floating.
    pub fn toggle_floating(&mut self, id: PaneId, area: Rect, gaps_in: u16, gaps_out: u16) {
        if let Some(i) = self.floating.iter().position(|f| f.id == id) {
            self.floating.remove(i);
            let target = self.history.iter().rev().copied().find(|p| self.tree.contains(*p));
            let target_area = target.and_then(|t| self.tiled_layout(area, gaps_in, gaps_out).rect_of(t)).unwrap_or(area);
            self.tree.insert(target, id, SplitHint::Auto, target_area);
            if self.layout == LayoutKind::Floating {
                self.layout = LayoutKind::Dwindle;
            }
        } else if self.tree.remove(id) {
            let rect = self.cascade_rect(area);
            self.floating.push(Float { id, rect });
        }
        self.focus(id);
    }

    /// A centered default rectangle for a new floating pane, offset so
    /// several don't stack exactly.
    pub fn cascade_rect(&self, area: Rect) -> Rect {
        let w = (area.w as u32 * 3 / 5).max(20).min(area.w as u32) as u16;
        let h = (area.h as u32 * 3 / 5).max(6).min(area.h as u32) as u16;
        let n = self.floating.len() as u16;
        let x = area.x + (area.w - w) / 2 + (n * 2) % (area.w - w + 1).max(1);
        let y = area.y + (area.h - h) / 2 + n % (area.h - h + 1).max(1);
        clamp_into(Rect::new(x, y, w, h), area)
    }

    /// Switch layout. Entering `floating` floats every tiled pane; leaving it
    /// tiles every floating pane again.
    pub fn set_layout(&mut self, kind: LayoutKind, area: Rect, gaps_in: u16, gaps_out: u16) {
        if kind == self.layout {
            return;
        }
        if kind == LayoutKind::Floating {
            let tiles = self.tiled_layout(area, gaps_in, gaps_out).tiles;
            let mut tiled = self.tree.leaves();
            if tiles.len() == tiled.len() {
                // Keep current geometry so the switch is seamless.
                for (id, rect) in tiles {
                    self.floating.insert(0, Float { id, rect });
                }
            } else {
                for id in tiled.drain(..) {
                    let rect = self.cascade_rect(area);
                    self.floating.insert(0, Float { id, rect });
                }
            }
            self.tree = Tree::new();
        } else if self.layout == LayoutKind::Floating {
            for f in std::mem::take(&mut self.floating) {
                self.tree.push(f.id, area);
            }
        }
        self.layout = kind;
        self.zoomed = false;
    }

    pub fn move_float(&mut self, id: PaneId, x: i32, y: i32, area: Rect) {
        if let Some(f) = self.floating.iter_mut().find(|f| f.id == id) {
            let nx = x.clamp(area.x as i32, (area.right() as i32 - f.rect.w as i32).max(area.x as i32));
            let ny = y.clamp(area.y as i32, (area.bottom() as i32 - f.rect.h as i32).max(area.y as i32));
            f.rect.x = nx as u16;
            f.rect.y = ny as u16;
        }
    }

    pub fn resize_float(&mut self, id: PaneId, dw: i32, dh: i32, area: Rect) {
        if let Some(f) = self.floating.iter_mut().find(|f| f.id == id) {
            f.rect.w = (f.rect.w as i32 + dw).clamp(8, area.w as i32) as u16;
            f.rect.h = (f.rect.h as i32 + dh).clamp(3, area.h as i32) as u16;
            f.rect = clamp_into(f.rect, area);
        }
    }

    pub fn set_float_rect(&mut self, id: PaneId, rect: Rect, area: Rect) {
        if let Some(f) = self.floating.iter_mut().find(|f| f.id == id) {
            f.rect = clamp_into(rect, area);
        }
    }
}

/// Fit `r` inside `area`, shrinking it if needed.
pub fn clamp_into(r: Rect, area: Rect) -> Rect {
    let w = r.w.min(area.w);
    let h = r.h.min(area.h);
    let x = r.x.clamp(area.x, area.right() - w);
    let y = r.y.clamp(area.y, area.bottom() - h);
    Rect::new(x, y, w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect::new(0, 0, 100, 40);

    #[test]
    fn focus_falls_back_to_previous() {
        let mut ws = Workspace::new(0, "1".into(), LayoutKind::Dwindle);
        ws.add_tiled(1, SplitHint::Auto, AREA, 0, 0);
        ws.add_tiled(2, SplitHint::Auto, AREA, 0, 0);
        ws.add_tiled(3, SplitHint::Auto, AREA, 0, 0);
        ws.focus(1);
        ws.focus(3);
        ws.remove(3);
        assert_eq!(ws.focused, Some(1));
    }

    #[test]
    fn toggle_floating_round_trip() {
        let mut ws = Workspace::new(0, "1".into(), LayoutKind::Dwindle);
        ws.add_tiled(1, SplitHint::Auto, AREA, 0, 0);
        ws.add_tiled(2, SplitHint::Auto, AREA, 0, 0);
        ws.toggle_floating(2, AREA, 0, 0);
        assert!(ws.is_floating(2));
        assert_eq!(ws.tree.leaves(), vec![1]);
        let (pl, _) = ws.placements(AREA, 0, 0);
        assert_eq!(pl.last().unwrap().id, 2);
        assert!(pl.last().unwrap().floating);
        ws.toggle_floating(2, AREA, 0, 0);
        assert!(!ws.is_floating(2));
        assert_eq!(ws.tree.len(), 2);
    }

    #[test]
    fn floating_layout_keeps_geometry_and_back() {
        let mut ws = Workspace::new(0, "1".into(), LayoutKind::Dwindle);
        ws.add_tiled(1, SplitHint::Auto, AREA, 0, 0);
        ws.add_tiled(2, SplitHint::Auto, AREA, 0, 0);
        ws.set_layout(LayoutKind::Floating, AREA, 0, 0);
        assert!(ws.tree.is_empty());
        let (pl, _) = ws.placements(AREA, 0, 0);
        assert_eq!(pl.len(), 2);
        assert_eq!(pl.iter().find(|p| p.id == 1).unwrap().rect, Rect::new(0, 0, 50, 40));
        ws.set_layout(LayoutKind::Grid, AREA, 0, 0);
        assert_eq!(ws.tree.len(), 2);
        assert!(ws.floating.is_empty());
    }

    #[test]
    fn zoom_shows_only_focused() {
        let mut ws = Workspace::new(0, "1".into(), LayoutKind::Dwindle);
        ws.add_tiled(1, SplitHint::Auto, AREA, 0, 0);
        ws.add_tiled(2, SplitHint::Auto, AREA, 0, 0);
        ws.zoomed = true;
        let (pl, _) = ws.placements(AREA, 0, 0);
        assert_eq!(pl, vec![Placement { id: 2, rect: AREA, floating: false }]);
    }

    #[test]
    fn floats_stay_on_screen() {
        let mut ws = Workspace::new(0, "1".into(), LayoutKind::Dwindle);
        ws.add_floating(1, Rect::new(10, 10, 30, 10));
        ws.move_float(1, 500, -5, AREA);
        assert_eq!(ws.floating[0].rect, Rect::new(70, 0, 30, 10));
        assert_eq!(clamp_into(Rect::new(90, 35, 300, 300), AREA), AREA);
    }
}
