//! Config hot reload: a background thread that notices when the config file
//! or a theme file changes and tells the event loop.
//!
//! Linux uses inotify (the thread sleeps in `read` until something happens);
//! other systems poll modification times every second.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::notify::{LoopMsg, Notifier};

/// Start watching `config` (and the `themes/` directory next to it).
pub fn spawn(config: PathBuf, notifier: Notifier) {
    let _ = std::thread::Builder::new().name("config-watch".into()).spawn(move || {
        #[cfg(target_os = "linux")]
        if inotify::watch(&config, &notifier) {
            return;
        }
        poll(&config, &notifier);
    });
}

fn mtimes(config: &Path) -> Vec<(PathBuf, Option<std::time::SystemTime>)> {
    let mut out = vec![(config.to_path_buf(), std::fs::metadata(config).and_then(|m| m.modified()).ok())];
    if let Some(dir) = config.parent()
        && let Ok(rd) = std::fs::read_dir(dir.join("themes"))
    {
        for e in rd.flatten() {
            let p = e.path();
            let t = e.metadata().and_then(|m| m.modified()).ok();
            out.push((p, t));
        }
    }
    out.sort();
    out
}

fn poll(config: &Path, notifier: &Notifier) {
    let mut last = mtimes(config);
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let now = mtimes(config);
        if now != last {
            last = now;
            if !notifier.send(LoopMsg::ConfigChanged) {
                return;
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod inotify {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;
    use std::time::Duration;

    use crate::notify::{LoopMsg, Notifier};

    /// Returns false if inotify can't be used (then the caller polls).
    pub fn watch(config: &Path, notifier: &Notifier) -> bool {
        let Some(dir) = config.parent() else { return false };
        let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
        if fd < 0 {
            return false;
        }
        let mask = libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO | libc::IN_CREATE | libc::IN_DELETE;
        let add = |p: &Path| -> bool {
            let Ok(c) = CString::new(p.as_os_str().as_bytes()) else { return false };
            unsafe { libc::inotify_add_watch(fd, c.as_ptr(), mask) >= 0 }
        };
        // The config directory may not exist yet; then fall back to polling,
        // which notices when it appears.
        if !add(dir) {
            unsafe { libc::close(fd) };
            return false;
        }
        let _ = add(&dir.join("themes"));
        let name = config.file_name().map(|n| n.as_bytes().to_vec()).unwrap_or_default();
        let mut buf = [0u8; 4096];
        loop {
            let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
            if n <= 0 {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                unsafe { libc::close(fd) };
                return true;
            }
            // Parse events: struct inotify_event { wd, mask, cookie, len, name[len] }.
            let mut relevant = false;
            let mut off = 0usize;
            let n = n as usize;
            while off + 16 <= n {
                let len = u32::from_ne_bytes([buf[off + 12], buf[off + 13], buf[off + 14], buf[off + 15]]) as usize;
                let raw = &buf[off + 16..(off + 16 + len).min(n)];
                let fname: Vec<u8> = raw.iter().copied().take_while(|b| *b != 0).collect();
                if fname == name || fname.ends_with(b".toml") || fname == b"themes" {
                    relevant = true;
                }
                if fname == b"themes" {
                    let _ = add(&config.parent().unwrap_or(Path::new("/")).join("themes"));
                }
                off += 16 + len;
            }
            if relevant {
                // Editors often write in several steps; let them finish.
                std::thread::sleep(Duration::from_millis(60));
                if !notifier.send(LoopMsg::ConfigChanged) {
                    unsafe { libc::close(fd) };
                    return true;
                }
            }
        }
    }
}
