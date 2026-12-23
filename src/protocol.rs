//! Client/server wire format: `[kind: u8][len: u32 little-endian][payload]`.

use std::io;

/// Largest payload we accept (a full 4K-screen frame is well under this).
pub const MAX_FRAME: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    // Client → server
    /// Attach with this terminal size.
    Hello { cols: u16, rows: u16 },
    Input(Vec<u8>),
    Resize { cols: u16, rows: u16 },
    /// Run a command (termnl msg / ls / kill); answered with Reply or Error.
    Command(String),
    // Server → client
    Output(Vec<u8>),
    Reply(String),
    Error(String),
    Exit(ExitReason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExitReason {
    /// The session ended.
    Quit,
    /// The user detached.
    Detach,
    /// Another client attached to this session.
    Replaced,
}

impl Msg {
    pub fn encode(&self) -> Vec<u8> {
        let (kind, payload): (u8, Vec<u8>) = match self {
            Msg::Hello { cols, rows } => (1, size_bytes(*cols, *rows)),
            Msg::Input(b) => (2, b.clone()),
            Msg::Resize { cols, rows } => (3, size_bytes(*cols, *rows)),
            Msg::Command(s) => (4, s.as_bytes().to_vec()),
            Msg::Output(b) => (10, b.clone()),
            Msg::Reply(s) => (11, s.as_bytes().to_vec()),
            Msg::Error(s) => (12, s.as_bytes().to_vec()),
            Msg::Exit(r) => (
                13,
                vec![match r {
                    ExitReason::Quit => 0,
                    ExitReason::Detach => 1,
                    ExitReason::Replaced => 2,
                }],
            ),
        };
        let mut out = Vec::with_capacity(5 + payload.len());
        out.push(kind);
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&payload);
        out
    }

    /// Take one complete message off the front of `buf`, if there is one.
    pub fn decode(buf: &mut Vec<u8>) -> io::Result<Option<Msg>> {
        if buf.len() < 5 {
            return Ok(None);
        }
        let len = u32::from_le_bytes([buf[1], buf[2], buf[3], buf[4]]) as usize;
        if len > MAX_FRAME {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too large"));
        }
        if buf.len() < 5 + len {
            return Ok(None);
        }
        let kind = buf[0];
        let payload: Vec<u8> = buf[5..5 + len].to_vec();
        buf.drain(..5 + len);
        let text = || String::from_utf8_lossy(&payload).into_owned();
        let size = || -> io::Result<(u16, u16)> {
            if payload.len() != 4 {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "bad size"));
            }
            Ok((u16::from_le_bytes([payload[0], payload[1]]), u16::from_le_bytes([payload[2], payload[3]])))
        };
        let msg = match kind {
            1 => {
                let (cols, rows) = size()?;
                Msg::Hello { cols, rows }
            }
            2 => Msg::Input(payload.clone()),
            3 => {
                let (cols, rows) = size()?;
                Msg::Resize { cols, rows }
            }
            4 => Msg::Command(text()),
            10 => Msg::Output(payload.clone()),
            11 => Msg::Reply(text()),
            12 => Msg::Error(text()),
            13 => Msg::Exit(match payload.first() {
                Some(1) => ExitReason::Detach,
                Some(2) => ExitReason::Replaced,
                _ => ExitReason::Quit,
            }),
            k => return Err(io::Error::new(io::ErrorKind::InvalidData, format!("unknown message kind {k}"))),
        };
        Ok(Some(msg))
    }
}

fn size_bytes(cols: u16, rows: u16) -> Vec<u8> {
    let mut v = cols.to_le_bytes().to_vec();
    v.extend_from_slice(&rows.to_le_bytes());
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_partial_frames() {
        let msgs = vec![
            Msg::Hello { cols: 120, rows: 40 },
            Msg::Input(b"\x1bh".to_vec()),
            Msg::Resize { cols: 1, rows: 2 },
            Msg::Command("workspace 2".into()),
            Msg::Output(vec![0; 1000]),
            Msg::Reply("ok".into()),
            Msg::Error("nope".into()),
            Msg::Exit(ExitReason::Detach),
        ];
        let mut wire: Vec<u8> = msgs.iter().flat_map(|m| m.encode()).collect();
        // Feed it in two pieces, split mid-frame.
        let mut buf = wire.split_off(7);
        std::mem::swap(&mut buf, &mut wire);
        let mut got = Vec::new();
        let mut acc = buf;
        while let Some(m) = Msg::decode(&mut acc).unwrap() {
            got.push(m);
        }
        acc.extend_from_slice(&wire);
        while let Some(m) = Msg::decode(&mut acc).unwrap() {
            got.push(m);
        }
        assert_eq!(got, msgs);
        assert!(acc.is_empty());
    }

    #[test]
    fn rejects_garbage() {
        let mut buf = vec![99, 0, 0, 0, 0];
        assert!(Msg::decode(&mut buf).is_err());
        let mut huge = vec![2, 0xff, 0xff, 0xff, 0xff];
        assert!(Msg::decode(&mut huge).is_err());
    }
}
