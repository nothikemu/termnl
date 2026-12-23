//! Messages from background threads (PTY readers, bar modules) to the event loop.

use std::sync::Arc;
use std::sync::mpsc::Sender;

pub type PaneId = u32;

#[derive(Debug)]
pub enum LoopMsg {
    /// Bytes read from a pane's PTY.
    PtyData(PaneId, Vec<u8>),
    /// The pane's PTY reached EOF (the child exited).
    PtyExit(PaneId),
    /// Output of a custom bar module (index into `bar.modules`, generation, text).
    Module(usize, u64, String),
    /// The config file or a theme file changed on disk.
    ConfigChanged,
}

/// Sends a message and wakes the event loop.
#[derive(Clone)]
pub struct Notifier {
    tx: Sender<LoopMsg>,
    waker: Option<Arc<mio::Waker>>,
}

impl Notifier {
    pub fn new(tx: Sender<LoopMsg>, waker: Option<Arc<mio::Waker>>) -> Notifier {
        Notifier { tx, waker }
    }

    /// Returns false when the loop is gone.
    pub fn send(&self, msg: LoopMsg) -> bool {
        if self.tx.send(msg).is_err() {
            return false;
        }
        if let Some(w) = &self.waker {
            let _ = w.wake();
        }
        true
    }
}
