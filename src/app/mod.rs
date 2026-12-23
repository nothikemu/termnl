//! The application state machine. I/O-agnostic: bytes in, frames out.

mod bar;
mod commands;
mod copy;
mod draw;
mod mouse;
mod palette;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use alacritty_terminal::term::TermMode;

use crate::command::Command;
use crate::config::Config;
use crate::frame::{Frame, Rect};
use crate::input::{InputEvent, Parser};
use crate::keymap::{self, Feed, Keymap};
use crate::keys::{self, Key, KeyEvent, Mods};
use crate::layout::{Divider, LayoutKind, SplitHint};
use crate::notify::{LoopMsg, Notifier, PaneId};
use crate::pane::{Pane, PaneEvent, SpawnOptions};
use crate::render::Renderer;
use crate::theme::Theme;
use crate::anim::{Easing, Tween, lerp_rect};
use crate::workspace::{Placement, Workspace};

/// How long a lone ESC may wait for the rest of a sequence.
const ESC_TIMEOUT: Duration = Duration::from_millis(25);
/// How long transient messages stay in the bar.
const STATUS_TIME: Duration = Duration::from_secs(6);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputMode {
    /// Keys go to programs (modal input only).
    Normal,
    /// Keys run window-management commands (modal input only).
    Command,
}

/// Why the layout changed, to decide whether to animate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimReason {
    /// Panes moved or resized (layout change, keyboard resize, swap…).
    Resize,
    /// A pane opened.
    Open,
    /// A pane closed.
    Close,
    /// Don't animate (mouse drags, terminal resize, workspace switch).
    None,
}

#[derive(Debug, Clone, Copy)]
struct PaneAnim {
    from: Rect,
    to: Rect,
    tween: Tween,
}

#[derive(Debug, Clone, Copy)]
struct WsAnim {
    from: usize,
    /// +1: new workspace comes from the right.
    dir: i32,
    tween: Tween,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    /// Every pane closed or the user quit.
    Quit,
    /// The user detached; the session keeps running (server mode).
    Detach,
}

pub struct App {
    pub cfg: Config,
    pub theme: Theme,
    modkey: Mods,
    pub cols: u16,
    pub rows: u16,
    pub session: String,
    /// True when a server hosts this app (detach is possible).
    pub detachable: bool,
    panes: HashMap<PaneId, Pane>,
    workspaces: Vec<Workspace>,
    active: usize,
    scratch: Option<PaneId>,
    scratch_visible: bool,
    next_id: PaneId,
    notifier: Notifier,
    parser: Parser,
    input_at: Option<Instant>,
    renderer: Renderer,
    frame: Frame,
    dirty: bool,
    last_frame: Option<Instant>,
    out: Vec<u8>,
    exit: Option<Exit>,
    /// Geometry of the active workspace from the last layout pass.
    placements: Vec<Placement>,
    dividers: Vec<Divider>,
    keymap: Keymap,
    command_keymap: Keymap,
    mode: InputMode,
    mode_key: Option<KeyEvent>,
    /// When the current multi-key sequence started.
    seq_at: Option<Instant>,
    /// The host terminal speaks the kitty keyboard protocol and we enabled it.
    kitty: bool,
    status: Option<(String, Instant)>,
    drag: Option<mouse::Drag>,
    /// The pane that last received a focus-in report.
    reported_focus: Option<PaneId>,
    palette: Option<palette::Palette>,
    copy: Option<copy::CopyMode>,
    /// Bar click regions: (x start, x end, workspace index).
    bar_hits: Vec<(u16, u16, usize)>,
    /// Latest output of each custom bar module.
    module_out: Vec<String>,
    /// Bumped on reload so old module threads stop.
    module_gen: Arc<AtomicU64>,
    clock_due: Option<Instant>,
    /// Where the config came from (for reloads).
    pub config_path: std::path::PathBuf,
    anim_reason: AnimReason,
    anims: HashMap<PaneId, PaneAnim>,
    ws_anim: Option<WsAnim>,
    /// Scratchpad slide: (showing, tween).
    scratch_anim: Option<(bool, Tween)>,
}

impl App {
    pub fn new(cols: u16, rows: u16, cfg: Config, notifier: Notifier) -> App {
        let mut app = App {
            theme: Theme::default(),
            modkey: Mods::ALT,
            cfg,
            cols,
            rows,
            session: "0".into(),
            detachable: false,
            panes: HashMap::new(),
            workspaces: Vec::new(),
            active: 0,
            scratch: None,
            scratch_visible: false,
            next_id: 1,
            notifier,
            parser: Parser::new(),
            input_at: None,
            renderer: Renderer::new(),
            frame: Frame::new(cols, rows),
            dirty: true,
            last_frame: None,
            out: Vec::new(),
            exit: None,
            placements: Vec::new(),
            dividers: Vec::new(),
            keymap: Keymap::default(),
            command_keymap: Keymap::default(),
            mode: InputMode::Normal,
            mode_key: None,
            seq_at: None,
            kitty: false,
            status: None,
            drag: None,
            reported_focus: None,
            palette: None,
            copy: None,
            bar_hits: Vec::new(),
            module_out: Vec::new(),
            module_gen: Arc::new(AtomicU64::new(0)),
            clock_due: None,
            config_path: crate::config::config_path(),
            anim_reason: AnimReason::None,
            anims: HashMap::new(),
            ws_anim: None,
            scratch_anim: None,
        };
        app.apply_config(None);
        app
    }

    /// (Re)apply settings from `self.cfg`. `old` is the previous config on reload.
    fn apply_config(&mut self, old: Option<&Config>) {
        let mut problems = Vec::new();
        self.modkey = keymap::parse_modifier(&self.cfg.input.modifier).unwrap_or_else(|e| {
            problems.push(format!("input.modifier: {e}"));
            Mods::ALT
        });
        let leader = (!self.cfg.input.leader.is_empty()).then(|| keys::parse_chord(&self.cfg.input.leader, self.modkey).ok()).flatten();
        let input = &self.cfg.input;
        match Keymap::build(&self.cfg.binds, input.default_binds, self.modkey, leader) {
            Ok(km) => self.keymap = km,
            Err(e) => problems.push(e),
        }
        match Keymap::build_command_mode(&self.cfg.binds, &self.cfg.command_binds, input.default_binds, self.modkey) {
            Ok(km) => self.command_keymap = km,
            Err(e) => problems.push(e),
        }
        self.mode_key = keys::parse_chord(&input.command_mode_key, self.modkey).ok();
        self.mode = InputMode::Normal;
        self.theme = match crate::theme::Theme::load(&self.cfg.theme, &crate::config::config_dir().join("themes")) {
            Ok(mut t) => {
                if let Err(e) = t.apply_overrides(&self.cfg.colors) {
                    problems.push(format!("[colors] {e}"));
                }
                t
            }
            Err(e) => {
                problems.push(e);
                crate::theme::Theme::default()
            }
        };
        self.out.extend_from_slice(self.host_mouse_modes().as_bytes());
        if let Some(p) = problems.into_iter().next() {
            self.set_status(p);
        }
        let count = self.cfg.workspaces.count.max(1);
        let default_layout = LayoutKind::parse(&self.cfg.layout.default).unwrap_or(LayoutKind::Dwindle);
        let highest_rule = self.cfg.workspace_rules.iter().map(|w| w.index).max().unwrap_or(0);
        while self.workspaces.len() < count.max(highest_rule) {
            let i = self.workspaces.len();
            let mut ws = Workspace::new((i + 1).to_string(), default_layout);
            ws.master_ratio = self.cfg.layout.master_ratio;
            ws.master_count = self.cfg.layout.master_count;
            self.workspaces.push(ws);
        }
        let area = self.work_area();
        let (gi, go) = self.gaps();
        for rule in self.cfg.workspace_rules.clone() {
            let ws = &mut self.workspaces[rule.index - 1];
            ws.name = rule.name.clone().unwrap_or_else(|| rule.index.to_string());
            // On reload, only touch the layout if the rule itself changed, so a
            // layout picked by hand survives unrelated config edits.
            let before = old.and_then(|o| o.workspace_rules.iter().find(|r| r.index == rule.index)).and_then(|r| r.layout.clone());
            if (old.is_none() || before != rule.layout)
                && let Some(kind) = rule.layout.as_deref().and_then(LayoutKind::parse)
            {
                ws.set_layout(kind, area, gi, go);
            }
        }
        if !self.cfg.input.kitty_keyboard && self.kitty {
            self.out.extend_from_slice(b"\x1b[<u");
            self.kitty = false;
        }
        self.anims.clear();
        self.renderer.invalidate();
        self.anim_reason = AnimReason::None;
        self.restart_modules();
        self.clock_due = None;
        self.relayout();
    }

    pub fn exit(&self) -> Option<Exit> {
        self.exit
    }

    fn ws(&self) -> &Workspace {
        &self.workspaces[self.active]
    }

    fn ws_mut(&mut self) -> &mut Workspace {
        &mut self.workspaces[self.active]
    }

    /// The focused pane: the scratchpad when shown, else the workspace's focus.
    pub fn focused(&self) -> Option<PaneId> {
        if self.scratch_visible && self.scratch.is_some() {
            return self.scratch;
        }
        self.ws().focused
    }

    fn focused_pane_mut(&mut self) -> Option<&mut Pane> {
        let id = self.focused()?;
        self.panes.get_mut(&id)
    }

    /// The screen area available to panes (everything but the bar).
    pub fn work_area(&self) -> Rect {
        match self.bar_rect() {
            Some(bar) if bar.y == 0 => Rect::new(0, 1, self.cols, self.rows - 1),
            Some(_) => Rect::new(0, 0, self.cols, self.rows - 1),
            None => Rect::new(0, 0, self.cols, self.rows),
        }
    }

    /// (Re)start the threads behind custom bar modules.
    fn restart_modules(&mut self) {
        let generation = self.module_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = generation;
        self.module_out = vec![String::new(); self.cfg.bar.modules.len()];
        if !self.cfg.bar.enabled {
            return;
        }
        let used: Vec<&String> = self.cfg.bar.left.iter().chain(&self.cfg.bar.center).chain(&self.cfg.bar.right).collect();
        for (i, m) in self.cfg.bar.modules.iter().enumerate() {
            if used.contains(&&m.name) {
                crate::util::spawn_module(i, m.command.clone(), m.interval, self.module_gen.clone(), self.notifier.clone());
            }
        }
    }

    /// Open the configured startup programs; a shell on workspace 1 if none.
    pub fn startup(&mut self) -> Result<(), String> {
        let rules = self.cfg.workspace_rules.clone();
        let mut opened_first = false;
        for rule in rules.iter().filter(|r| !r.startup.is_empty()) {
            self.active = rule.index - 1;
            for cmd in &rule.startup {
                if let Err(e) = self.open_pane(Some(cmd), None, false) {
                    self.set_status(format!("startup `{cmd}`: {e}"));
                } else if rule.index == 1 {
                    opened_first = true;
                }
            }
        }
        self.active = 0;
        if !opened_first {
            self.open_pane(None, None, false)?;
        }
        self.relayout();
        Ok(())
    }

    fn gaps(&self) -> (u16, u16) {
        (self.cfg.appearance.gaps_in, self.cfg.appearance.gaps_out)
    }

    /// The part of a pane's box its program draws into.
    pub fn content_rect(&self, r: Rect) -> Rect {
        if self.cfg.appearance.border > 0 { r.inset(1) } else { r }
    }

    fn set_status(&mut self, msg: impl Into<String>) {
        let mut msg: String = msg.into();
        if let Some(home) = std::env::var_os("HOME").and_then(|h| h.into_string().ok()).filter(|h| h.len() > 1) {
            msg = msg.replace(&home, "~");
        }
        self.status = Some((msg, Instant::now()));
        self.dirty = true;
    }

    fn spawn_pane(&mut self, command: Option<&str>) -> Result<PaneId, String> {
        let id = self.next_id;
        self.next_id += 1;
        let shell = self.cfg.shell();
        let cwd = if self.cfg.general.inherit_cwd { self.focused().and_then(|f| self.panes.get(&f)).and_then(|p| p.cwd()) } else { None };
        let env = vec![("TERMNL_SESSION".to_string(), self.session.clone())];
        let opts = SpawnOptions { shell: &shell, command, cwd, env, scrollback: self.cfg.general.scrollback };
        let area = self.content_rect(self.work_area());
        let pane = Pane::spawn(id, area.w, area.h, opts, self.notifier.clone()).map_err(|e| e.0)?;
        self.panes.insert(id, pane);
        Ok(id)
    }

    /// The first window rule whose `command` glob matches `cmd` (whole line or
    /// program name).
    fn rule_for_command(&self, cmd: &str) -> Option<crate::config::WindowRule> {
        let program = cmd.split_whitespace().next().unwrap_or("");
        let base = program.rsplit('/').next().unwrap_or(program);
        self.cfg
            .rules
            .iter()
            .find(|r| r.command.as_deref().is_some_and(|g| crate::util::glob(g, cmd) || crate::util::glob(g, base)))
            .cloned()
    }

    /// Open a pane on the active workspace (or where a window rule sends it).
    pub fn open_pane(&mut self, command: Option<&str>, split: Option<SplitHint>, floating: bool) -> Result<PaneId, String> {
        let rule = command.and_then(|c| self.rule_for_command(c)).unwrap_or_default();
        let target = match rule.workspace {
            Some(n) if n >= 1 => {
                self.ensure_workspace(n - 1)?;
                n - 1
            }
            _ => self.active,
        };
        let floating = floating || rule.floating == Some(true);
        let id = self.spawn_pane(command)?;
        self.anim_reason = AnimReason::Open;
        let area = self.work_area();
        let (gi, go) = self.gaps();
        let ws = &mut self.workspaces[target];
        if floating || ws.layout == LayoutKind::Floating {
            let mut rect = ws.cascade_rect(area);
            if rule.width.is_some() || rule.height.is_some() {
                let w = rule.width.unwrap_or(rect.w).clamp(8, area.w);
                let h = rule.height.unwrap_or(rect.h).clamp(3, area.h);
                rect = Rect::new(area.x + (area.w - w) / 2, area.y + (area.h - h) / 2, w, h);
            }
            ws.add_floating(id, rect);
        } else {
            ws.add_tiled(id, split.unwrap_or(SplitHint::Auto), area, gi, go);
        }
        if rule.fullscreen == Some(true) {
            ws.zoomed = true;
        }
        if target == self.active {
            self.hide_scratch();
        } else {
            self.set_status(format!("opened on workspace {}", target + 1));
        }
        self.relayout();
        Ok(id)
    }

    /// Apply title-matching window rules once per pane.
    fn apply_title_rules(&mut self, id: PaneId) {
        let Some(pane) = self.panes.get(&id) else { return };
        if pane.title_rule_applied {
            return;
        }
        let title = pane.title.clone();
        let Some(rule) = self.cfg.rules.iter().find(|r| r.title.as_deref().is_some_and(|g| crate::util::glob(g, &title))).cloned() else {
            return;
        };
        if let Some(p) = self.panes.get_mut(&id) {
            p.title_rule_applied = true;
        }
        let Some(wi) = self.workspaces.iter().position(|w| w.contains(id)) else { return };
        let area = self.work_area();
        let (gi, go) = self.gaps();
        if let Some(f) = rule.floating
            && f != self.workspaces[wi].is_floating(id)
        {
            self.workspaces[wi].toggle_floating(id, area, gi, go);
            if f && (rule.width.is_some() || rule.height.is_some()) {
                let w = rule.width.unwrap_or(area.w * 3 / 5).clamp(8, area.w);
                let h = rule.height.unwrap_or(area.h * 3 / 5).clamp(3, area.h);
                let rect = Rect::new(area.x + (area.w - w) / 2, area.y + (area.h - h) / 2, w, h);
                self.workspaces[wi].set_float_rect(id, rect, area);
            }
        }
        if rule.fullscreen == Some(true) {
            self.workspaces[wi].focus(id);
            self.workspaces[wi].zoomed = true;
        }
        if let Some(n) = rule.workspace
            && n >= 1
            && n - 1 != wi
            && self.ensure_workspace(n - 1).is_ok()
        {
            let floating_rect = self.workspaces[wi].floating.iter().find(|f| f.id == id).map(|f| f.rect);
            self.workspaces[wi].remove(id);
            let target = &mut self.workspaces[n - 1];
            match floating_rect {
                Some(r) => target.add_floating(id, r),
                None => {
                    target.tree.push(id, area);
                    target.focus(id);
                }
            }
        }
        self.relayout();
    }

    /// Remove a pane from wherever it lives and drop it (killing its process).
    fn remove_pane(&mut self, id: PaneId) {
        self.anim_reason = AnimReason::Close;
        if self.copy.as_ref().is_some_and(|c| c.pane == id) {
            self.copy = None;
        }
        if self.scratch == Some(id) {
            self.scratch = None;
            self.scratch_visible = false;
        }
        for ws in &mut self.workspaces {
            ws.remove(id);
        }
        self.panes.remove(&id);
        if self.panes.is_empty() && self.cfg.general.exit_when_empty {
            self.exit = Some(Exit::Quit);
        }
        self.relayout();
    }

    fn easing(&self) -> Easing {
        Easing::parse(&self.cfg.animations.easing).unwrap_or(Easing::Linear)
    }

    fn tween(&self, now: Instant) -> Tween {
        Tween::new(now, Duration::from_millis(self.cfg.animations.duration_ms), self.easing())
    }

    /// Where a pane is drawn right now (mid-animation or at rest).
    fn visible_rect(&self, id: PaneId, target: Rect, now: Instant) -> Rect {
        match self.anims.get(&id) {
            Some(a) if a.to == target && !a.tween.done(now) => lerp_rect(a.from, a.to, a.tween.progress(now)),
            _ => target,
        }
    }

    /// Start tweens from the old placements to the new ones.
    fn start_pane_anims(&mut self, new: &[Placement], reason: AnimReason, now: Instant) {
        let a = &self.cfg.animations;
        let enabled = a.enabled && a.duration_ms > 0;
        let animate_moves = enabled
            && match reason {
                AnimReason::Resize => a.resize,
                AnimReason::Open => a.resize || a.open,
                AnimReason::Close => a.close,
                AnimReason::None => false,
            };
        let animate_new = enabled && reason == AnimReason::Open && a.open;
        let mut anims = HashMap::new();
        for p in new {
            let old = self.placements.iter().find(|o| o.id == p.id);
            let anim = match old {
                Some(o) if o.rect != p.rect && animate_moves => {
                    let from = self.visible_rect(o.id, o.rect, now);
                    Some(PaneAnim { from, to: p.rect, tween: self.tween(now) })
                }
                None if animate_new => {
                    let (w, h) = ((p.rect.w / 2).max(3).min(p.rect.w), (p.rect.h / 2).max(3).min(p.rect.h));
                    let from = Rect::new(p.rect.x + (p.rect.w - w) / 2, p.rect.y + (p.rect.h - h) / 2, w, h);
                    Some(PaneAnim { from, to: p.rect, tween: self.tween(now) })
                }
                // Keep a running tween if its destination is unchanged.
                _ => self.anims.get(&p.id).copied().filter(|x| x.to == p.rect && !x.tween.done(now)),
            };
            if let Some(anim) = anim {
                anims.insert(p.id, anim);
            }
        }
        self.anims = anims;
    }

    /// Recompute geometry for the active workspace and resize PTYs to match.
    pub fn relayout(&mut self) {
        let area = self.work_area();
        let (gi, go) = self.gaps();
        let (placements, layout) = self.ws().placements(area, gi, go);
        let reason = std::mem::replace(&mut self.anim_reason, AnimReason::Resize);
        self.start_pane_anims(&placements, reason, Instant::now());
        for pl in &placements {
            let inner = self.content_rect(pl.rect);
            if let Some(p) = self.panes.get_mut(&pl.id) {
                p.resize(inner.w, inner.h);
            }
        }
        self.placements = placements;
        self.dividers = layout.dividers;
        if let Some(r) = self.scratch_rect()
            && let Some(id) = self.scratch
        {
            let inner = self.content_rect(r);
            if let Some(p) = self.panes.get_mut(&id) {
                p.resize(inner.w, inner.h);
            }
        }
        self.dirty = true;
    }

    fn scratch_rect(&self) -> Option<Rect> {
        self.scratch?;
        let area = self.work_area();
        let w = ((area.w as f32 * self.cfg.scratchpad.width.clamp(0.1, 1.0)) as u16).max(10).min(area.w);
        let h = ((area.h as f32 * self.cfg.scratchpad.height.clamp(0.1, 1.0)) as u16).max(3).min(area.h);
        Some(Rect::new(area.x + (area.w - w) / 2, area.y, w, h))
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.cols = cols.max(1);
        self.rows = rows.max(1);
        self.renderer.invalidate();
        self.anim_reason = AnimReason::None;
        self.relayout();
    }

    /// Reload the config file. On error, keep the current config and say why.
    pub fn reload(&mut self) -> Result<(), String> {
        let new = crate::config::load(&self.config_path).map_err(|e| e.short())?;
        let old = std::mem::replace(&mut self.cfg, new);
        self.status = None;
        self.apply_config(Some(&old));
        if self.status.is_none() {
            self.set_status("config reloaded");
        }
        Ok(())
    }

    /// True while anything is animating.
    fn animating(&self, now: Instant) -> bool {
        self.anims.values().any(|a| !a.tween.done(now))
            || self.ws_anim.is_some_and(|a| !a.tween.done(now))
            || self.scratch_anim.is_some_and(|(_, t)| !t.done(now))
    }

    /// Repaint everything on the next frame (e.g. after a client attaches).
    pub fn invalidate(&mut self) {
        self.renderer.invalidate();
        self.dirty = true;
    }

    /// A (new) client attached: forget the old terminal's state and repaint.
    pub fn client_attached(&mut self, cols: u16, rows: u16) {
        self.kitty = false;
        self.parser = Parser::new();
        self.drag = None;
        self.out.extend_from_slice(self.host_mouse_modes().as_bytes());
        self.resize(cols, rows);
        self.invalidate();
    }

    pub fn clear_exit(&mut self) {
        self.exit = None;
    }

    pub fn pane_count(&self) -> usize {
        self.panes.len()
    }

    pub fn workspaces_in_use(&self) -> usize {
        self.workspaces.iter().filter(|w| !w.is_empty()).count()
    }

    pub fn input(&mut self, bytes: &[u8], now: Instant) {
        let events = self.parser.feed(bytes);
        self.input_at = self.parser.has_pending().then_some(now);
        for ev in events {
            self.handle_event(ev);
        }
    }

    fn handle_event(&mut self, ev: InputEvent) {
        match ev {
            InputEvent::Key(k) => self.handle_key(k),
            InputEvent::Paste(data) => self.paste(&data),
            InputEvent::SyncOutput(on) => self.renderer.sync = on,
            InputEvent::KittyKeyboard => {
                if self.cfg.input.kitty_keyboard && !self.kitty {
                    // Flag 1: disambiguate escape codes (Alt+key, Esc, Ctrl+i vs Tab…).
                    self.out.extend_from_slice(b"\x1b[>1u");
                    self.kitty = true;
                }
            }
            InputEvent::Mouse(m) => self.handle_mouse(m),
            InputEvent::Focus(on) => self.host_focus(on),
        }
    }

    fn handle_key(&mut self, k: KeyEvent) {
        if self.palette.is_some() {
            self.palette_key(k);
            return;
        }
        if self.copy.is_some() {
            // Bindings using the modifier still work; everything else drives copy mode.
            if k.mods.contains(self.modkey) && !self.keymap.is_pending() {
                let feed = self.keymap.feed(k);
                if let Feed::Run(cmd) = feed {
                    self.run(cmd);
                }
                return;
            }
            self.copy_key(k);
            return;
        }
        if self.cfg.input.modal {
            if Some(k) == self.mode_key && !self.command_keymap.is_pending() {
                self.set_mode(if self.mode == InputMode::Normal { InputMode::Command } else { InputMode::Normal });
                return;
            }
            if self.mode == InputMode::Normal {
                // Normal mode passes keys through, except leader sequences.
                let leader = self.keymap_leader();
                if self.keymap.is_pending() || (leader.is_some() && Some(k) == leader) {
                    let feed = self.keymap.feed(k);
                    self.handle_feed(feed);
                } else {
                    self.forward_key(k);
                }
                return;
            }
            if k == KeyEvent::plain(Key::Esc) && !self.command_keymap.is_pending() {
                self.set_mode(InputMode::Normal);
                return;
            }
            let feed = self.command_keymap.feed(k);
            // In command mode unbound keys are swallowed.
            if let Feed::Forward(_) = feed {
                return;
            }
            self.handle_feed(feed);
            return;
        }
        let feed = self.keymap.feed(k);
        self.handle_feed(feed);
    }

    fn handle_feed(&mut self, feed: Feed) {
        self.seq_at = None;
        match feed {
            Feed::Run(cmd) => {
                self.run(cmd);
            }
            Feed::Pending => {
                self.seq_at = Some(Instant::now());
                self.dirty = true;
            }
            Feed::Forward(keys) => {
                for k in keys {
                    self.forward_key(k);
                }
            }
            Feed::Drop => {}
        }
    }

    fn keymap_leader(&self) -> Option<KeyEvent> {
        (!self.cfg.input.leader.is_empty()).then(|| keys::parse_chord(&self.cfg.input.leader, self.modkey).ok()).flatten()
    }

    /// The host terminal gained or lost focus: tell the focused program if it asked.
    fn host_focus(&mut self, on: bool) {
        if let Some(p) = self.focused_pane_mut()
            && p.mode().contains(TermMode::FOCUS_IN_OUT)
        {
            p.write(if on { b"\x1b[I" } else { b"\x1b[O" });
        }
    }

    /// Send focus-out/in reports (CSI O / CSI I) when focus moves between panes.
    fn report_focus_change(&mut self) {
        let now = self.focused();
        if now == self.reported_focus {
            return;
        }
        for (id, seq) in [(self.reported_focus, b"\x1b[O"), (now, b"\x1b[I")] {
            if let Some(p) = id.and_then(|id| self.panes.get_mut(&id))
                && p.mode().contains(TermMode::FOCUS_IN_OUT)
            {
                p.write(seq);
            }
        }
        self.reported_focus = now;
    }

    fn set_mode(&mut self, mode: InputMode) {
        self.mode = mode;
        self.command_keymap.reset();
        self.dirty = true;
    }

    fn seq_timeout(&self) -> Duration {
        Duration::from_millis(self.cfg.input.sequence_timeout_ms.max(50))
    }

    fn forward_key(&mut self, k: KeyEvent) {
        if let Some(p) = self.focused_pane_mut() {
            p.scroll_to_bottom();
            let app_cursor = p.mode().contains(TermMode::APP_CURSOR);
            p.write(&keys::encode(&k, app_cursor));
        }
    }

    fn paste(&mut self, data: &[u8]) {
        if self.palette.is_some() {
            self.palette_paste(data);
            return;
        }
        if let Some(p) = self.focused_pane_mut() {
            p.scroll_to_bottom();
            if p.mode().contains(TermMode::BRACKETED_PASTE) {
                p.write(b"\x1b[200~");
                p.write(data);
                p.write(b"\x1b[201~");
            } else {
                p.write(data);
            }
        }
    }

    /// Run a command, showing errors in the bar. Returns any text output.
    pub fn run(&mut self, cmd: Command) -> Option<String> {
        match self.execute(cmd) {
            Ok(out) => out,
            Err(e) => {
                self.set_status(e);
                None
            }
        }
    }

    pub fn on_msg(&mut self, msg: LoopMsg) {
        match msg {
            LoopMsg::PtyData(id, data) => {
                let Some(p) = self.panes.get_mut(&id) else { return };
                let mut title_changed = false;
                for ev in p.process(&data) {
                    match ev {
                        PaneEvent::Clipboard(text) => self.out.extend_from_slice(osc52(&text).as_bytes()),
                        PaneEvent::Bell => self.out.push(0x07),
                        PaneEvent::TitleChanged => title_changed = true,
                    }
                }
                if title_changed && !self.cfg.rules.is_empty() {
                    self.apply_title_rules(id);
                }
                self.dirty = true;
            }
            LoopMsg::PtyExit(id) => {
                if self.panes.contains_key(&id) {
                    self.remove_pane(id);
                }
            }
            LoopMsg::ConfigChanged => {
                if let Err(e) = self.reload() {
                    self.set_status(e);
                }
            }
            LoopMsg::Module(i, generation, text) => {
                if generation == self.module_gen.load(Ordering::SeqCst)
                    && let Some(slot) = self.module_out.get_mut(i)
                    && *slot != text
                {
                    *slot = text;
                    self.dirty = true;
                }
            }
        }
    }

    fn frame_interval(&self) -> Duration {
        Duration::from_micros(1_000_000 / self.cfg.general.fps.clamp(1, 1000) as u64)
    }

    /// When the loop must wake up next, if ever.
    pub fn next_deadline(&self) -> Option<Instant> {
        let mut d: Option<Instant> = None;
        let mut min = |t: Instant| d = Some(d.map_or(t, |x: Instant| x.min(t)));
        if let Some(t) = self.input_at {
            min(t + ESC_TIMEOUT);
        }
        if self.dirty || !self.out.is_empty() {
            min(self.last_frame.map_or_else(Instant::now, |t| t + self.frame_interval()));
        }
        if let Some((_, t)) = &self.status {
            min(*t + STATUS_TIME);
        }
        if let Some(t) = self.seq_at {
            min(t + self.seq_timeout());
        }
        if let Some(t) = self.clock_due {
            min(t);
        }
        let now = Instant::now();
        if self.animating(now) {
            min(self.last_frame.map_or(now, |t| t + self.frame_interval()));
        }
        d
    }

    /// Run timers and render if due. Returns bytes to write to the terminal.
    pub fn tick(&mut self, now: Instant) -> Vec<u8> {
        if let Some(t) = self.input_at
            && now >= t + ESC_TIMEOUT
        {
            self.input_at = None;
            for ev in self.parser.flush() {
                self.handle_event(ev);
            }
        }
        if let Some(t) = self.seq_at
            && now >= t + self.seq_timeout()
        {
            let feed = if self.cfg.input.modal && self.mode == InputMode::Command {
                match self.command_keymap.timeout() {
                    Feed::Forward(_) => Feed::Drop,
                    f => f,
                }
            } else {
                self.keymap.timeout()
            };
            self.handle_feed(feed);
        }
        if let Some((_, t)) = &self.status
            && now >= *t + STATUS_TIME
        {
            self.status = None;
            self.dirty = true;
        }
        if self.clock_due.is_none_or(|t| now >= t) {
            let has_clock = self.cfg.bar.enabled && [&self.cfg.bar.left, &self.cfg.bar.center, &self.cfg.bar.right].iter().any(|v| v.iter().any(|m| m == "clock"));
            self.clock_due = has_clock.then(|| now + crate::util::until_clock_tick(&self.cfg.bar.clock_format));
            if has_clock {
                self.dirty = true;
            }
        }
        if self.animating(now) {
            self.dirty = true;
        } else {
            if !self.anims.is_empty() || self.ws_anim.is_some() || self.scratch_anim.is_some() {
                // Draw the final resting frame once.
                self.dirty = true;
            }
            self.anims.clear();
            self.ws_anim = None;
            self.scratch_anim = None;
        }
        self.report_focus_change();
        if self.dirty && self.last_frame.is_none_or(|t| now >= t + self.frame_interval()) {
            self.draw();
            let mut buf = std::mem::take(&mut self.out);
            self.renderer.render(&self.frame, &mut buf);
            self.dirty = false;
            self.last_frame = Some(now);
            return buf;
        }
        std::mem::take(&mut self.out)
    }
}

/// OSC 52 sequence that sets the host clipboard.
pub fn osc52(text: &str) -> String {
    format!("\x1b]52;c;{}\x07", base64(text.as_bytes()))
}

pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64_matches_rfc4648() {
        assert_eq!(super::base64(b""), "");
        assert_eq!(super::base64(b"f"), "Zg==");
        assert_eq!(super::base64(b"fo"), "Zm8=");
        assert_eq!(super::base64(b"foobar"), "Zm9vYmFy");
    }
}
