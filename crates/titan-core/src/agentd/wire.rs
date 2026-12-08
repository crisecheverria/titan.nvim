//! What the app and `titan-agentd` say to each other over a unix socket
//! (Swift's `DaemonMessage`, the Claude-session half of it).
//!
//! Framing as Swift's: a 4-byte big-endian length (of everything after
//! it), a 1-byte tag, the payload. Byte streams (input, output, stderr,
//! sent) carry a 16-byte session id then raw bytes; everything else is
//! JSON. The tags are Swift's; the JSON is ours (times are Unix seconds,
//! ids are strings), since the GPUI app runs a daemon of its own on its own
//! socket and never talks to Swift Titan's.

use serde::{Deserialize, Serialize};

/// Bump on any change to messages or framing: the socket name carries it,
/// so an app never talks to a daemon from an incompatible build.
pub const VERSION: u32 = 1;

/// The most a frame may hold. A Claude line is a few megabytes at most; a
/// peer that claims more is broken, or wants the other side to buffer
/// without end.
pub const MAX_FRAME: u32 = 128 * 1024 * 1024;

/// A session's id: 16 random bytes, shown as a UUID.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id(pub [u8; 16]);

impl Id {
    pub fn random() -> Self {
        let mut bytes = [0u8; 16];
        if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
            let _ = std::io::Read::read_exact(&mut f, &mut bytes);
        }
        // Version 4, variant 1, so it reads as any UUID does.
        bytes[6] = (bytes[6] & 0x0f) | 0x40;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        Self(bytes)
    }

    pub fn parse(text: &str) -> Option<Self> {
        let hex: String = text.chars().filter(|c| *c != '-').collect();
        if hex.len() != 32 {
            return None;
        }
        let mut bytes = [0u8; 16];
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok()?;
        }
        Some(Self(bytes))
    }
}

impl std::fmt::Display for Id {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (i, b) in self.0.iter().enumerate() {
            if matches!(i, 4 | 6 | 8 | 10) {
                f.write_str("-")?;
            }
            write!(f, "{b:02X}")?;
        }
        Ok(())
    }
}

impl std::fmt::Debug for Id {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(self, f)
    }
}

impl Serialize for Id {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Id {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        Id::parse(&text).ok_or_else(|| serde::de::Error::custom("not an id"))
    }
}

/// A process on pipes: `claude -p`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Spawn {
    pub id: Id,
    /// An absolute path; the daemon's PATH is whatever launched it.
    pub executable: String,
    pub arguments: Vec<String>,
    pub cwd: Option<String>,
    /// The whole environment, not additions: the child gets exactly this.
    pub env: Vec<(String, String)>,
}

/// A line to write once the running turn ends, rather than now (which
/// Claude folds into the running turn). Kept by the daemon, so it goes in
/// with the app closed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Queued {
    pub id: Id,
    /// The app's own name for it, to take it back or see it go in.
    pub item: String,
    /// One JSON line, without its newline.
    pub line: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub id: Id,
    pub command: Vec<String>,
    pub cwd: Option<String>,
    pub running: bool,
    pub pid: Option<i32>,
    /// A turn is running and nobody is asked anything.
    pub working: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    // App → daemon
    Hello { version: u32 },
    Attach { id: Id },
    Input { id: Id, data: Vec<u8> },
    Close { id: Id },
    List,
    Spawn(Spawn),
    Signal { id: Id, signal: i32 },
    Enqueue(Queued),
    Dequeue { id: Id, item: String },

    // Daemon → app
    Welcome { version: u32, pid: i32 },
    Output { id: Id, data: Vec<u8> },
    Exited { id: Id, status: i32 },
    Sessions(Vec<SessionInfo>),
    Failed { id: Option<Id>, reason: String },
    /// Sent on attach, before the log: when the process started (what came
    /// before is in Claude's transcript) and, if a turn is running, when
    /// that turn's message went in. Unix seconds.
    Spawned { id: Id, running: bool, started_at: f64, busy_since: Option<f64> },
    Stderr { id: Id, data: Vec<u8> },
    /// A line an app wrote to the process, replayed from the log on attach.
    Sent { id: Id, data: Vec<u8> },
    /// The end of the replayed log; output from here on is live.
    CaughtUp { id: Id },
    /// On attach, before `CaughtUp`: a line still queued.
    QueuedLine(Queued),
    /// A queued line went in: a new turn started.
    Flushed { id: Id, item: String },
}

#[repr(u8)]
#[derive(Clone, Copy)]
enum Tag {
    Hello = 1,
    Attach = 3,
    Input = 4,
    Close = 6,
    List = 7,
    Spawn = 8,
    Signal = 9,
    Enqueue = 10,
    Dequeue = 11,
    Welcome = 64,
    Output = 67,
    Exited = 68,
    Sessions = 69,
    Failed = 70,
    Spawned = 71,
    Stderr = 72,
    Sent = 73,
    CaughtUp = 74,
    Queued = 75,
    Flushed = 76,
}

#[derive(Serialize, Deserialize)]
struct JId {
    id: Id,
}
#[derive(Serialize, Deserialize)]
struct JVersion {
    version: u32,
}
#[derive(Serialize, Deserialize)]
struct JWelcome {
    version: u32,
    pid: i32,
}
#[derive(Serialize, Deserialize)]
struct JExited {
    id: Id,
    status: i32,
}
#[derive(Serialize, Deserialize)]
struct JFailed {
    id: Option<Id>,
    reason: String,
}
#[derive(Serialize, Deserialize)]
struct JSignal {
    id: Id,
    signal: i32,
}
#[derive(Serialize, Deserialize)]
struct JItem {
    id: Id,
    item: String,
}
#[derive(Serialize, Deserialize)]
struct JSpawned {
    id: Id,
    running: bool,
    started_at: f64,
    busy_since: Option<f64>,
}
#[derive(Serialize, Deserialize)]
struct JSessions {
    sessions: Vec<SessionInfo>,
}

impl Message {
    /// The whole frame, length first.
    pub fn encode(&self) -> Vec<u8> {
        fn j<T: Serialize>(v: &T) -> Vec<u8> {
            serde_json::to_vec(v).unwrap_or_default()
        }
        fn bytes(id: &Id, data: &[u8]) -> Vec<u8> {
            let mut out = Vec::with_capacity(16 + data.len());
            out.extend_from_slice(&id.0);
            out.extend_from_slice(data);
            out
        }
        let (tag, payload) = match self {
            Message::Hello { version } => (Tag::Hello, j(&JVersion { version: *version })),
            Message::Attach { id } => (Tag::Attach, j(&JId { id: *id })),
            Message::Input { id, data } => (Tag::Input, bytes(id, data)),
            Message::Close { id } => (Tag::Close, j(&JId { id: *id })),
            Message::List => (Tag::List, Vec::new()),
            Message::Spawn(s) => (Tag::Spawn, j(s)),
            Message::Signal { id, signal } => (Tag::Signal, j(&JSignal { id: *id, signal: *signal })),
            Message::Enqueue(q) => (Tag::Enqueue, j(q)),
            Message::Dequeue { id, item } => (Tag::Dequeue, j(&JItem { id: *id, item: item.clone() })),
            Message::Welcome { version, pid } => (Tag::Welcome, j(&JWelcome { version: *version, pid: *pid })),
            Message::Output { id, data } => (Tag::Output, bytes(id, data)),
            Message::Exited { id, status } => (Tag::Exited, j(&JExited { id: *id, status: *status })),
            Message::Sessions(list) => (Tag::Sessions, j(&JSessions { sessions: list.clone() })),
            Message::Failed { id, reason } => (Tag::Failed, j(&JFailed { id: *id, reason: reason.clone() })),
            Message::Spawned { id, running, started_at, busy_since } => {
                (Tag::Spawned, j(&JSpawned { id: *id, running: *running, started_at: *started_at, busy_since: *busy_since }))
            }
            Message::Stderr { id, data } => (Tag::Stderr, bytes(id, data)),
            Message::Sent { id, data } => (Tag::Sent, bytes(id, data)),
            Message::CaughtUp { id } => (Tag::CaughtUp, j(&JId { id: *id })),
            Message::QueuedLine(q) => (Tag::Queued, j(q)),
            Message::Flushed { id, item } => (Tag::Flushed, j(&JItem { id: *id, item: item.clone() })),
        };
        let mut frame = Vec::with_capacity(5 + payload.len());
        frame.extend_from_slice(&(1 + payload.len() as u32).to_be_bytes());
        frame.push(tag as u8);
        frame.extend_from_slice(&payload);
        frame
    }

    fn decode(tag: u8, payload: &[u8]) -> Option<Self> {
        fn j<'a, T: Deserialize<'a>>(p: &'a [u8]) -> Option<T> {
            serde_json::from_slice(p).ok()
        }
        let split = || -> Option<(Id, Vec<u8>)> {
            let id: [u8; 16] = payload.get(..16)?.try_into().ok()?;
            Some((Id(id), payload[16..].to_vec()))
        };
        Some(match tag {
            1 => Message::Hello { version: j::<JVersion>(payload)?.version },
            3 => Message::Attach { id: j::<JId>(payload)?.id },
            4 => split().map(|(id, data)| Message::Input { id, data })?,
            6 => Message::Close { id: j::<JId>(payload)?.id },
            7 => Message::List,
            8 => Message::Spawn(j(payload)?),
            9 => j::<JSignal>(payload).map(|s| Message::Signal { id: s.id, signal: s.signal })?,
            10 => Message::Enqueue(j(payload)?),
            11 => j::<JItem>(payload).map(|i| Message::Dequeue { id: i.id, item: i.item })?,
            64 => j::<JWelcome>(payload).map(|w| Message::Welcome { version: w.version, pid: w.pid })?,
            67 => split().map(|(id, data)| Message::Output { id, data })?,
            68 => j::<JExited>(payload).map(|e| Message::Exited { id: e.id, status: e.status })?,
            69 => Message::Sessions(j::<JSessions>(payload)?.sessions),
            70 => j::<JFailed>(payload).map(|f| Message::Failed { id: f.id, reason: f.reason })?,
            71 => j::<JSpawned>(payload)
                .map(|s| Message::Spawned { id: s.id, running: s.running, started_at: s.started_at, busy_since: s.busy_since })?,
            72 => split().map(|(id, data)| Message::Stderr { id, data })?,
            73 => split().map(|(id, data)| Message::Sent { id, data })?,
            74 => Message::CaughtUp { id: j::<JId>(payload)?.id },
            75 => Message::QueuedLine(j(payload)?),
            76 => j::<JItem>(payload).map(|i| Message::Flushed { id: i.id, item: i.item })?,
            _ => return None,
        })
    }
}

/// Turns a byte stream back into messages, across reads that split frames.
#[derive(Default)]
pub struct Decoder {
    buffer: Vec<u8>,
    /// A frame claimed more than `MAX_FRAME`: nothing more can be trusted
    /// from this stream, and its owner should close it.
    pub corrupt: bool,
}

impl Decoder {
    pub fn feed(&mut self, data: &[u8]) -> Vec<Message> {
        if self.corrupt {
            return Vec::new();
        }
        self.buffer.extend_from_slice(data);
        let mut messages = Vec::new();
        let mut offset = 0;
        while self.buffer.len() - offset >= 5 {
            let length = u32::from_be_bytes(self.buffer[offset..offset + 4].try_into().unwrap());
            if length == 0 || length > MAX_FRAME {
                self.corrupt = true;
                self.buffer.clear();
                return messages;
            }
            let end = offset + 4 + length as usize;
            if self.buffer.len() < end {
                break;
            }
            let tag = self.buffer[offset + 4];
            if let Some(m) = Message::decode(tag, &self.buffer[offset + 5..end]) {
                messages.push(m);
            }
            offset = end;
        }
        self.buffer.drain(..offset);
        messages
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip_across_split_reads() {
        let id = Id::random();
        let messages = vec![
            Message::Hello { version: VERSION },
            Message::Spawn(Spawn {
                id,
                executable: "/bin/claude".into(),
                arguments: vec!["-p".into()],
                cwd: Some("/tmp".into()),
                env: vec![("A".into(), "b".into())],
            }),
            Message::Input { id, data: b"{\"type\":\"user\"}\n".to_vec() },
            Message::Spawned { id, running: true, started_at: 1.5, busy_since: None },
            Message::QueuedLine(Queued { id, item: "q1".into(), line: "{}".into() }),
            Message::Failed { id: None, reason: "no".into() },
            Message::Sessions(vec![SessionInfo { id, command: vec!["c".into()], cwd: None, running: true, pid: Some(3), working: false }]),
        ];
        let bytes: Vec<u8> = messages.iter().flat_map(|m| m.encode()).collect();
        let mut decoder = Decoder::default();
        let mut out = Vec::new();
        for chunk in bytes.chunks(7) {
            out.extend(decoder.feed(chunk));
        }
        assert_eq!(out, messages);
        assert_eq!(Id::parse(&id.to_string()), Some(id));
        let mut bad = Decoder::default();
        assert!(bad.feed(&[0, 0, 0, 0, 1]).is_empty() && bad.corrupt);
    }
}
