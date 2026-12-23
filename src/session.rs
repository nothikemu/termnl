//! Session sockets: where they live, how to find, name and query them.

use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use crate::error::Result;
use crate::protocol::Msg;

/// `$XDG_RUNTIME_DIR/termnl`, else `/tmp/termnl-<uid>`. Created with mode 0700.
pub fn socket_dir() -> Result<PathBuf> {
    let dir = match std::env::var_os("TERMNL_SOCKET_DIR") {
        Some(d) => PathBuf::from(d),
        None => match std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()) {
            Some(d) => PathBuf::from(d).join("termnl"),
            None => PathBuf::from(format!("/tmp/termnl-{}", unsafe { libc::getuid() })),
        },
    };
    if !dir.exists() {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
    }
    let meta = std::fs::metadata(&dir)?;
    if meta.permissions().mode() & 0o077 != 0 {
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(dir)
}

pub fn socket_path(name: &str) -> Result<PathBuf> {
    Ok(socket_dir()?.join(format!("{name}.sock")))
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) && !name.starts_with('.')
}

/// Names of live sessions, most recently active first. Stale sockets are removed.
pub fn list() -> Result<Vec<String>> {
    let dir = socket_dir()?;
    let mut found = Vec::new();
    for e in std::fs::read_dir(&dir)?.flatten() {
        let path = e.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".sock")) else { continue };
        if UnixStream::connect(&path).is_ok() {
            let mtime = e.metadata().and_then(|m| m.modified()).ok();
            found.push((mtime, name.to_string()));
        } else {
            let _ = std::fs::remove_file(&path);
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    Ok(found.into_iter().map(|(_, n)| n).collect())
}

/// The smallest unused numeric name: "0", "1", …
pub fn next_name() -> Result<String> {
    let live = list()?;
    Ok((0..).map(|i: u32| i.to_string()).find(|n| !live.contains(n)).unwrap_or_else(|| "0".into()))
}

/// Pick a session: the given name, else `$TERMNL_SESSION`, else the most recent.
pub fn resolve(name: Option<&str>) -> Result<String> {
    if let Some(n) = name {
        return Ok(n.to_string());
    }
    if let Ok(n) = std::env::var("TERMNL_SESSION")
        && !n.is_empty()
    {
        return Ok(n);
    }
    list()?.into_iter().next().ok_or_else(|| crate::err!("no running sessions (start one with `termnl`)"))
}

/// Send one command to a session and wait for the answer.
pub fn command(name: &str, cmd: &str) -> Result<std::result::Result<String, String>> {
    let path = socket_path(name)?;
    let mut s = UnixStream::connect(&path).map_err(|e| crate::err!("no session `{name}` ({e})"))?;
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    s.write_all(&Msg::Command(cmd.to_string()).encode())?;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        if let Some(m) = Msg::decode(&mut buf)? {
            return Ok(match m {
                Msg::Reply(r) => Ok(r),
                Msg::Error(e) => Err(e),
                other => Err(format!("unexpected reply {other:?}")),
            });
        }
        let n = s.read(&mut chunk)?;
        if n == 0 {
            // The session may end before answering `quit`.
            return Ok(Ok(String::new()));
        }
        buf.extend_from_slice(&chunk[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert!(valid_name("work"));
        assert!(valid_name("my-session_2.0"));
        assert!(!valid_name(""));
        assert!(!valid_name("../etc"));
        assert!(!valid_name(".hidden"));
        assert!(!valid_name("a b"));
    }
}
