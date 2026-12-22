//! Small helpers: local time formatting, glob matching, fuzzy matching,
//! and background runners for custom bar modules.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::notify::{LoopMsg, Notifier};

/// Format the current local time with strftime(3).
pub fn strftime_now(fmt: &str) -> String {
    let Ok(cfmt) = std::ffi::CString::new(fmt) else { return String::new() };
    let now = unsafe { libc::time(std::ptr::null_mut()) };
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&now, &mut tm) }.is_null() {
        return String::new();
    }
    let mut buf = [0u8; 128];
    let n = unsafe { libc::strftime(buf.as_mut_ptr().cast(), buf.len(), cfmt.as_ptr(), &tm) };
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

/// Time until the clock text can next change: the next second when the format
/// shows seconds, otherwise the next minute.
pub fn until_clock_tick(fmt: &str) -> Duration {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let shows_seconds = ["%S", "%T", "%s", "%r", "%c", "%X"].iter().any(|s| fmt.contains(s));
    let period = if shows_seconds { 1_000 } else { 60_000 };
    let ms = now.as_millis() as u64;
    Duration::from_millis(period - ms % period + 5)
}

/// Shell-style glob with `*` and `?`, case-sensitive.
pub fn glob(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Fuzzy subsequence match. Returns a score (higher is better) and the
/// matched character positions, or None.
pub fn fuzzy(query: &str, text: &str) -> Option<(i32, Vec<usize>)> {
    if query.is_empty() {
        return Some((0, Vec::new()));
    }
    let q: Vec<char> = query.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    let t: Vec<char> = text.chars().collect();
    let tl: Vec<char> = text.to_lowercase().chars().collect();
    if tl.len() != t.len() {
        return None;
    }
    let mut positions = Vec::with_capacity(q.len());
    let mut score = 0;
    let mut qi = 0;
    let mut last: Option<usize> = None;
    for (i, c) in tl.iter().enumerate() {
        if qi < q.len() && *c == q[qi] {
            let boundary = i == 0 || matches!(t[i - 1], ' ' | '-' | '_' | ':' | '/' | '.');
            score += 10;
            if boundary {
                score += 8;
            }
            if let Some(l) = last {
                if l + 1 == i {
                    score += 6;
                } else {
                    score -= (i - l) as i32;
                }
            } else {
                score -= i as i32 / 2;
            }
            positions.push(i);
            last = Some(i);
            qi += 1;
        }
    }
    if qi < q.len() {
        return None;
    }
    Some((score - t.len() as i32 / 8, positions))
}

/// Start a thread that runs `command` every `interval` seconds and reports
/// its first output line, until `generation` changes.
pub fn spawn_module(index: usize, command: String, interval: u64, generation: Arc<AtomicU64>, notifier: Notifier) {
    let mine = generation.load(Ordering::SeqCst);
    let _ = std::thread::Builder::new().name(format!("bar-module-{index}")).spawn(move || {
        loop {
            if generation.load(Ordering::SeqCst) != mine {
                return;
            }
            let out = std::process::Command::new("/bin/sh")
                .args(["-c", &command])
                .stdin(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .output();
            let text = match out {
                Ok(o) => String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("").trim().to_string(),
                Err(e) => format!("({e})"),
            };
            if generation.load(Ordering::SeqCst) != mine || !notifier.send(LoopMsg::Module(index, mine, text)) {
                return;
            }
            std::thread::sleep(Duration::from_secs(interval.max(1)));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs() {
        assert!(glob("htop", "htop"));
        assert!(glob("*vim*", "nvim src/main.rs"));
        assert!(glob("h?op", "htop"));
        assert!(glob("*", ""));
        assert!(!glob("htop", "htop -d 5"));
        assert!(glob("htop*", "htop -d 5"));
        assert!(!glob("a*b", "acd"));
    }

    #[test]
    fn fuzzy_ranks_word_starts_and_runs() {
        let (a, pos) = fuzzy("nf", "new-float").unwrap();
        assert_eq!(pos, vec![0, 4]);
        let (b, _) = fuzzy("nf", "send focus").unwrap();
        assert!(a > b);
        assert!(fuzzy("xyz", "new-pane").is_none());
        let (c, _) = fuzzy("lay", "layout next").unwrap();
        let (d, _) = fuzzy("lay", "balance layout").unwrap();
        assert!(c > d);
    }

    #[test]
    fn clock_formats() {
        assert_eq!(strftime_now("%%"), "%");
        assert!(until_clock_tick("%H:%M") <= Duration::from_secs(61));
        assert!(until_clock_tick("%H:%M:%S") <= Duration::from_millis(1010));
    }
}
