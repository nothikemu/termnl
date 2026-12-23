//! Executing commands against the app state.

use std::fmt::Write as _;

use super::{App, Exit, InputMode};
use crate::command::{Command, LayoutArg, ModeArg, unescape};
use crate::layout::{self, Direction, LayoutKind};
use crate::workspace::Workspace;

/// Most workspaces `workspace N` will create.
const MAX_WORKSPACES: usize = 99;

impl App {
    /// Execute a command. `Ok(Some(text))` carries output for `termnl msg`.
    pub fn execute(&mut self, cmd: Command) -> Result<Option<String>, String> {
        let area = self.work_area();
        let (gi, go) = self.gaps();
        match cmd {
            Command::NewPane { split, cmd } => {
                self.open_pane(cmd.as_deref(), split, false)?;
            }
            Command::NewFloat { cmd } => {
                self.open_pane(cmd.as_deref(), None, true)?;
            }
            Command::Close => {
                let id = self.focused().ok_or("no pane to close")?;
                self.remove_pane(id);
            }
            Command::Focus(dir) => self.focus_dir(dir),
            Command::FocusCycle(step) => self.focus_cycle(step),
            Command::Move(dir) => self.move_dir(dir),
            Command::Resize(dir, n) => self.resize_dir(dir, n)?,
            Command::Fullscreen => {
                let ws = self.ws_mut();
                if ws.focused.is_some() {
                    ws.zoomed = !ws.zoomed;
                }
                self.relayout();
            }
            Command::ToggleFloat => {
                let id = self.ws().focused.ok_or("no pane to float")?;
                self.ws_mut().toggle_floating(id, area, gi, go);
                self.relayout();
            }
            Command::Layout(arg) => {
                let cycle: Vec<LayoutKind> = self.cfg.layout.cycle.iter().filter_map(|s| LayoutKind::parse(s)).collect();
                let cur = self.ws().layout;
                let kind = match arg {
                    LayoutArg::Set(k) => k,
                    LayoutArg::Next => cur.cycle(1, &cycle),
                    LayoutArg::Prev => cur.cycle(-1, &cycle),
                };
                self.ws_mut().set_layout(kind, area, gi, go);
                self.set_status(format!("layout: {}", kind.name()));
                self.relayout();
            }
            Command::Balance => {
                let ratio = self.cfg.layout.master_ratio;
                let ws = self.ws_mut();
                ws.tree.balance();
                ws.master_ratio = ratio;
                self.relayout();
            }
            Command::MasterCount(d) => {
                let ws = self.ws_mut();
                ws.master_count = (ws.master_count as i32 + d).max(1) as usize;
                self.relayout();
            }
            Command::Workspace(n) => self.switch_workspace(n - 1)?,
            Command::WorkspaceCycle(step) => {
                let n = self.workspaces.len() as i32;
                let next = ((self.active as i32 + step) % n + n) % n;
                self.switch_workspace(next as usize)?;
            }
            Command::SendTo(n) => self.send_to_workspace(n - 1, false)?,
            Command::MoveTo(n) => self.send_to_workspace(n - 1, true)?,
            Command::Scratchpad => self.toggle_scratchpad()?,
            Command::Palette => self.open_palette(),
            Command::CopyMode => self.enter_copy_mode(false)?,
            Command::Search => self.enter_copy_mode(true)?,
            Command::FocusPane(id) => {
                let wi = self.workspaces.iter().position(|w| w.contains(id)).ok_or_else(|| format!("no pane {id}"))?;
                self.switch_workspace(wi)?;
                self.focus_id(id);
            }
            Command::Theme(name) => {
                let mut t = crate::theme::Theme::load(&name, &crate::config::config_dir().join("themes"))?;
                t.apply_overrides(&self.cfg.colors)?;
                self.theme = t;
                self.set_status(format!("theme: {name}"));
            }
            Command::Scroll(n) => {
                if let Some(p) = self.focused_pane_mut() {
                    p.scroll(n);
                }
            }
            Command::ScrollPage(dir) => {
                if let Some(p) = self.focused_pane_mut() {
                    let page = p.rows.saturating_sub(2).max(1) as i32;
                    p.scroll(dir * page);
                }
            }
            Command::Detach => {
                if !self.detachable {
                    return Err("this session runs without a server, so it can't detach (start termnl without --no-server)".into());
                }
                self.exit = Some(Exit::Detach);
            }
            Command::Exec(cmd) => spawn_detached(&cmd).map_err(|e| format!("exec `{cmd}`: {e}"))?,
            Command::SendKeys(text) => {
                let bytes = unescape(&text);
                let p = self.focused_pane_mut().ok_or("no focused pane")?;
                p.write(&bytes);
            }
            Command::Mode(m) => {
                if !self.cfg.input.modal {
                    return Err("modal input is off (set input.modal = true)".into());
                }
                let mode = match m {
                    ModeArg::Normal => InputMode::Normal,
                    ModeArg::Command => InputMode::Command,
                    ModeArg::Toggle if self.mode == InputMode::Normal => InputMode::Command,
                    ModeArg::Toggle => InputMode::Normal,
                };
                self.set_mode(mode);
            }
            Command::Rename(name) => {
                self.ws_mut().name = name;
                self.dirty = true;
            }
            Command::Reload => self.reload()?,
            Command::Quit => {
                self.panes.clear();
                self.exit = Some(Exit::Quit);
            }
            Command::ListPanes => return Ok(Some(self.list_panes())),
            Command::ListWorkspaces => return Ok(Some(self.list_workspaces())),
            Command::Capture => {
                let id = self.focused().ok_or("no focused pane")?;
                return Ok(self.panes.get(&id).map(|p| p.screen_text()));
            }
            Command::Version => return Ok(Some(format!("termnl {}", env!("CARGO_PKG_VERSION")))),
        }
        self.dirty = true;
        Ok(None)
    }

    fn focus_id(&mut self, id: u32) {
        self.hide_scratch();
        self.ws_mut().focus(id);
        if self.ws().layout == LayoutKind::Monocle || self.ws().zoomed {
            self.relayout();
        }
        self.dirty = true;
    }

    fn focus_dir(&mut self, dir: Direction) {
        let Some(cur) = self.ws().focused else { return };
        let monocle = self.ws().layout == LayoutKind::Monocle || self.ws().zoomed;
        if monocle {
            // Only one pane is visible: left/up = previous, right/down = next.
            self.focus_cycle(dir.sign());
            return;
        }
        let tiles: Vec<_> = self.placements.iter().map(|p| (p.id, p.rect)).collect();
        if let Some(next) = layout::neighbor(&tiles, cur, dir) {
            self.focus_id(next);
        }
    }

    fn focus_cycle(&mut self, step: i32) {
        let panes = self.ws().panes();
        if panes.is_empty() {
            return;
        }
        let i = self.ws().focused.and_then(|f| panes.iter().position(|p| *p == f)).unwrap_or(0) as i32;
        let n = panes.len() as i32;
        let next = panes[(((i + step) % n + n) % n) as usize];
        self.focus_id(next);
    }

    fn move_dir(&mut self, dir: Direction) {
        let area = self.work_area();
        let Some(cur) = self.ws().focused else { return };
        if self.ws().is_floating(cur) {
            let (dx, dy) = match dir {
                Direction::Left => (-4, 0),
                Direction::Right => (4, 0),
                Direction::Up => (0, -2),
                Direction::Down => (0, 2),
            };
            if let Some(f) = self.ws().floating.iter().find(|f| f.id == cur) {
                let (x, y) = (f.rect.x as i32 + dx, f.rect.y as i32 + dy);
                self.ws_mut().move_float(cur, x, y, area);
            }
        } else {
            let tiles: Vec<_> = self.placements.iter().filter(|p| !p.floating).map(|p| (p.id, p.rect)).collect();
            match layout::neighbor(&tiles, cur, dir) {
                Some(other) => self.ws_mut().tree.swap(cur, other),
                None => return,
            }
        }
        self.relayout();
    }

    fn resize_dir(&mut self, dir: Direction, n: i32) -> Result<(), String> {
        let area = self.work_area();
        let (gi, go) = self.gaps();
        let cur = self.ws().focused.ok_or("no pane to resize")?;
        let ws = &mut self.workspaces[self.active];
        if ws.is_floating(cur) {
            let (dw, dh) = match dir {
                Direction::Left => (-n, 0),
                Direction::Right => (n, 0),
                Direction::Up => (0, -n),
                Direction::Down => (0, n),
            };
            ws.resize_float(cur, dw, dh, area);
        } else {
            match ws.layout {
                LayoutKind::Dwindle => {
                    if !ws.tree.resize(cur, dir, n, area.inset(go), gi) {
                        return Err("nothing to resize in that direction".into());
                    }
                }
                LayoutKind::MasterStack => {
                    if dir.axis() != layout::Dir::Horizontal {
                        return Err("master-stack resizes left and right".into());
                    }
                    let delta = dir.sign() as f32 * n as f32 / area.w.max(1) as f32;
                    ws.master_ratio = (ws.master_ratio + delta).clamp(0.1, 0.9);
                }
                other => return Err(format!("the {} layout has no sizes to change", other.name())),
            }
        }
        self.relayout();
        Ok(())
    }

    pub(super) fn ensure_workspace(&mut self, index: usize) -> Result<(), String> {
        if index >= MAX_WORKSPACES {
            return Err(format!("workspace {} is out of range (1-{MAX_WORKSPACES})", index + 1));
        }
        let default_layout = LayoutKind::parse(&self.cfg.layout.default).unwrap_or(LayoutKind::Dwindle);
        while self.workspaces.len() <= index {
            let i = self.workspaces.len();
            let mut ws = Workspace::new((i + 1).to_string(), default_layout);
            ws.master_ratio = self.cfg.layout.master_ratio;
            ws.master_count = self.cfg.layout.master_count;
            self.workspaces.push(ws);
        }
        Ok(())
    }

    pub fn switch_workspace(&mut self, index: usize) -> Result<(), String> {
        self.ensure_workspace(index)?;
        if index == self.active {
            return Ok(());
        }
        let a = &self.cfg.animations;
        if a.enabled && a.workspace && a.duration_ms > 0 {
            let now = std::time::Instant::now();
            let dir = if index > self.active { 1 } else { -1 };
            self.ws_anim = Some(super::WsAnim { from: self.active, dir, tween: self.tween(now) });
        }
        self.active = index;
        self.hide_scratch();
        self.anim_reason = super::AnimReason::None;
        self.placements.clear();
        self.relayout();
        Ok(())
    }

    pub(super) fn hide_scratch(&mut self) {
        if self.scratch_visible {
            self.scratch_visible = false;
            self.start_scratch_anim(false);
        }
    }

    fn start_scratch_anim(&mut self, showing: bool) {
        let a = &self.cfg.animations;
        if a.enabled && a.duration_ms > 0 {
            self.scratch_anim = Some((showing, self.tween(std::time::Instant::now())));
        }
    }

    fn send_to_workspace(&mut self, index: usize, follow: bool) -> Result<(), String> {
        self.ensure_workspace(index)?;
        if index == self.active {
            return Ok(());
        }
        let id = self.ws().focused.ok_or("no pane to send")?;
        let area = self.work_area();
        let floating = self.ws().is_floating(id);
        let rect = self.ws().floating.iter().find(|f| f.id == id).map(|f| f.rect);
        self.ws_mut().remove(id);
        let target = &mut self.workspaces[index];
        match rect {
            Some(r) if floating => target.add_floating(id, r),
            _ if target.layout == LayoutKind::Floating => {
                let r = target.cascade_rect(area);
                target.add_floating(id, r);
            }
            _ => {
                target.tree.push(id, area);
                target.focus(id);
            }
        }
        if follow {
            self.active = index;
        }
        self.relayout();
        Ok(())
    }

    fn toggle_scratchpad(&mut self) -> Result<(), String> {
        if self.scratch.is_none() {
            let cmd = self.cfg.scratchpad.command.clone();
            let id = self.spawn_pane((!cmd.is_empty()).then_some(cmd.as_str()))?;
            self.scratch = Some(id);
            self.scratch_visible = true;
        } else {
            self.scratch_visible = !self.scratch_visible;
        }
        self.start_scratch_anim(self.scratch_visible);
        self.anim_reason = super::AnimReason::None;
        self.relayout();
        Ok(())
    }

    fn list_panes(&self) -> String {
        let mut out = String::new();
        for (wi, ws) in self.workspaces.iter().enumerate() {
            for id in ws.panes() {
                if let Some(p) = self.panes.get(&id) {
                    let _ = writeln!(
                        out,
                        "{id}\tworkspace={}\t{}x{}\t{}{}{}\t{}",
                        wi + 1,
                        p.cols,
                        p.rows,
                        if ws.is_floating(id) { "floating" } else { "tiled" },
                        if ws.focused == Some(id) { ",focused" } else { "" },
                        if wi == self.active { ",visible" } else { "" },
                        p.title
                    );
                }
            }
        }
        if let Some(id) = self.scratch
            && let Some(p) = self.panes.get(&id)
        {
            let _ = writeln!(out, "{id}\tscratchpad\t{}x{}\t{}\t{}", p.cols, p.rows, if self.scratch_visible { "shown" } else { "hidden" }, p.title);
        }
        out
    }

    fn list_workspaces(&self) -> String {
        let mut out = String::new();
        for (i, ws) in self.workspaces.iter().enumerate() {
            let _ = writeln!(
                out,
                "{}\t{}\t{}\tpanes={}{}",
                i + 1,
                ws.name,
                ws.layout.name(),
                ws.panes().len(),
                if i == self.active { "\tactive" } else { "" }
            );
        }
        out
    }
}

/// Run `sh -c cmd` in its own session with no terminal attached.
pub fn spawn_detached(cmd: &str) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command as Proc, Stdio};
    let mut c = Proc::new("/bin/sh");
    c.args(["-c", cmd]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // SAFETY: setsid is async-signal-safe.
    unsafe {
        c.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = c.spawn()?;
    // Reap it in the background so it doesn't linger as a zombie.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
