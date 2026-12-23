//! The status bar: workspaces, layout, mode, title, clock, session, custom modules.

use super::{App, InputMode};
use crate::frame::{self, Frame, Style};
use crate::util;

/// A rendered piece of the bar.
struct Seg {
    text: String,
    style: Style,
    /// Workspace index this segment switches to when clicked.
    workspace: Option<usize>,
}

impl App {
    fn bar_module(&self, name: &str) -> Vec<Seg> {
        let t = &self.theme;
        let base = Style::new(t.bar_fg, t.bar_bg);
        match name {
            "workspaces" => {
                let mut v = Vec::new();
                let shown = self.cfg.workspaces.count.max(self.active + 1);
                for (i, ws) in self.workspaces.iter().enumerate() {
                    if i >= shown && ws.is_empty() {
                        continue;
                    }
                    let style = if i == self.active {
                        Style::new(t.workspace_active_fg, t.workspace_active_bg).bold()
                    } else if !ws.is_empty() {
                        Style::new(t.workspace_occupied_fg, t.bar_bg)
                    } else {
                        Style::new(t.workspace_empty_fg, t.bar_bg)
                    };
                    v.push(Seg { text: format!(" {} ", ws.name), style, workspace: Some(i) });
                }
                v
            }
            "layout" => {
                let ws = self.ws();
                let sym = if ws.zoomed { "[F]" } else { ws.layout.symbol() };
                vec![Seg { text: format!(" {sym} "), style: Style::new(t.accent, t.bar_bg), workspace: None }]
            }
            "mode" => {
                let label = if self.palette.is_some() {
                    Some("PALETTE".to_string())
                } else if self.copy.is_some() {
                    Some("COPY".to_string())
                } else if self.cfg.input.modal {
                    Some(match self.mode {
                        InputMode::Normal => "NORMAL".to_string(),
                        InputMode::Command => "COMMAND".to_string(),
                    })
                } else {
                    None
                };
                let mut v = Vec::new();
                if let Some(l) = label {
                    v.push(Seg { text: format!(" {l} "), style: Style::new(t.mode_fg, t.mode_bg).bold(), workspace: None });
                }
                if self.seq_at.is_some() {
                    v.push(Seg { text: " …".into(), style: Style::new(t.accent, t.bar_bg), workspace: None });
                }
                v
            }
            "title" => {
                let title = self.focused().and_then(|id| self.panes.get(&id)).map(|p| p.title.clone()).unwrap_or_default();
                vec![Seg { text: title, style: base, workspace: None }]
            }
            "clock" => vec![Seg { text: format!(" {} ", util::strftime_now(&self.cfg.bar.clock_format)), style: base, workspace: None }],
            "session" => vec![Seg { text: format!(" [{}] ", self.session), style: Style::new(t.workspace_empty_fg, t.bar_bg), workspace: None }],
            custom => {
                let i = self.cfg.bar.modules.iter().position(|m| m.name == custom);
                let text = i.and_then(|i| self.module_out.get(i)).cloned().unwrap_or_default();
                if text.is_empty() {
                    return Vec::new();
                }
                vec![Seg { text: format!(" {text} "), style: base, workspace: None }]
            }
        }
    }

    fn segments(&self, names: &[String]) -> Vec<Seg> {
        names.iter().flat_map(|n| self.bar_module(n)).collect()
    }

    pub(super) fn draw_bar(&mut self, frame: &mut Frame) {
        self.bar_hits.clear();
        let Some(bar) = self.bar_rect() else { return };
        let t = &self.theme;
        let base = Style::new(t.bar_fg, t.bar_bg);
        frame.fill(bar, ' ', base);
        let y = bar.y;
        let w = bar.w;

        if let Some((msg, _)) = &self.status {
            // Messages (errors especially) get the whole bar so they're readable.
            let style = Style::new(t.mode_fg, t.mode_bg);
            frame.fill(bar, ' ', style);
            frame.text(1, y, &frame::truncate(msg, w.saturating_sub(2)), style, w);
            return;
        }
        let left = self.segments(&self.cfg.bar.left);
        let right = self.segments(&self.cfg.bar.right);
        let center = self.segments(&self.cfg.bar.center);

        let mut x = 0;
        for s in &left {
            let start = x;
            x = frame.text(x, y, &s.text, s.style, w);
            if let Some(i) = s.workspace {
                self.bar_hits.push((start, x, i));
            }
        }
        let left_end = x;
        let right_w: u16 = right.iter().map(|s| frame::str_width(&s.text)).sum();
        let right_start = w.saturating_sub(right_w).max(left_end);
        let mut rx = right_start;
        for s in &right {
            rx = frame.text(rx, y, &s.text, s.style, w);
        }
        // Center in the whole bar when it fits, else in the free space.
        let avail = right_start.saturating_sub(left_end).saturating_sub(2);
        let text: String = center.iter().map(|s| s.text.as_str()).collect();
        let text = frame::truncate(&text, avail);
        let cw = frame::str_width(&text);
        let mut cx = (w.saturating_sub(cw)) / 2;
        if cx < left_end + 1 || cx + cw + 1 > right_start {
            cx = left_end + 1 + avail.saturating_sub(cw) / 2;
        }
        let style = center.first().map(|s| s.style).unwrap_or(base);
        frame.text(cx, y, &text, style, right_start);
    }

    pub(super) fn bar_click(&mut self, x: u16) {
        if let Some(i) = self.bar_workspace_at(x) {
            let _ = self.switch_workspace(i);
        }
    }

    pub(super) fn bar_workspace_at(&self, x: u16) -> Option<usize> {
        self.bar_hits.iter().find(|(a, b, _)| x >= *a && x < *b).map(|(_, _, i)| *i)
    }

    /// Display string for the key bound to a command (palette hints).
    pub(super) fn key_hint(&self, cmd: &crate::command::Command) -> String {
        self.keymap.key_for(cmd).unwrap_or_default()
    }
}
