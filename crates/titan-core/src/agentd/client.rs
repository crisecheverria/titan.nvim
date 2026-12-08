//! The app's connection to `titan-agentd`, started on demand (Swift's
//! `DaemonClient.agents`). Sessions register for their own messages by id;
//! a reader thread decodes frames, parses Claude's lines as JSON, and hands
//! them to the session's channel as `ProcessEvent`s tagged with the
//! generation the session gave, just as its own child's would be.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde_json::Value;

use super::wire::{Decoder, Id, Message, SessionInfo, VERSION};
use crate::process::{EventSender, ProcessEvent, Tagged};

struct Handler {
    events: EventSender,
    generation: u64,
}

#[derive(Default)]
struct Inner {
    writer: Option<mpsc::Sender<Vec<u8>>>,
    stream: Option<UnixStream>,
    /// Bumped per connection, so a dropped one's reader can tell it was
    /// let go on purpose (`disconnect`) rather than lost.
    connection: u64,
    handlers: HashMap<Id, Handler>,
    list_waiters: Vec<mpsc::Sender<Vec<SessionInfo>>>,
}

pub struct DaemonClient {
    pub socket: PathBuf,
    /// `titan-agentd`, launched when nothing answers. None: only connect.
    pub executable: Option<PathBuf>,
    inner: Mutex<Inner>,
}

/// Where the app's daemon listens: its own support folder, never Swift
/// Titan's; the version is in the name, so a build never talks to an
/// incompatible daemon.
pub fn socket_path() -> PathBuf {
    if let Some(path) = std::env::var_os("TITAN_GPUI_AGENTD_SOCKET").filter(|p| !p.is_empty()) {
        return PathBuf::from(path);
    }
    socket_in(&crate::paths::support_dir())
}

/// The daemon's socket in folder `dir`.
pub fn socket_in(dir: &Path) -> PathBuf {
    dir.join(format!("agentd-v{VERSION}.sock"))
}

/// Where Titan's daemon listens, without making its folder: Benji's
/// sessions from before it had a daemon of its own still run there.
pub fn titan_socket() -> PathBuf {
    if let Some(path) = std::env::var_os("TITAN_GPUI_AGENTD_SOCKET").filter(|p| !p.is_empty()) {
        return PathBuf::from(path);
    }
    socket_in(&crate::paths::support_dir_path())
}

/// Benji's own daemon, in its folder (`BENJI_AGENTD_SOCKET` for another
/// place), so Benji needs nothing of Titan's. `TITAN_GPUI_AGENTD=0`: none.
pub fn benji() -> Option<Arc<DaemonClient>> {
    static BENJI: OnceLock<Option<Arc<DaemonClient>>> = OnceLock::new();
    BENJI
        .get_or_init(|| {
            if std::env::var("TITAN_GPUI_AGENTD").is_ok_and(|v| v == "0") {
                return None;
            }
            let socket = std::env::var_os("BENJI_AGENTD_SOCKET")
                .filter(|p| !p.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| socket_in(&crate::paths::benji_dir()));
            let executable = executable();
            (executable.is_some() || std::env::var_os("BENJI_AGENTD_SOCKET").is_some()).then(|| Arc::new(DaemonClient::new(socket, executable)))
        })
        .clone()
}

/// The client for the daemon at `socket`: `own` (the app's own daemon)
/// when it's that one, else one that only connects, never launches (the
/// other app's daemon, as Open in Titan hands over, or one from before);
/// one per socket, kept.
pub fn at(socket: &Path, own: Option<Arc<DaemonClient>>) -> Arc<DaemonClient> {
    if let Some(own) = own.filter(|c| c.socket == socket) {
        return own;
    }
    static OTHERS: OnceLock<Mutex<HashMap<PathBuf, Arc<DaemonClient>>>> = OnceLock::new();
    OTHERS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(socket.to_path_buf())
        .or_insert_with(|| Arc::new(DaemonClient::new(socket.to_path_buf(), None)))
        .clone()
}

/// The daemon's binary: beside `titan` and `titan-mcp`.
pub fn executable() -> Option<PathBuf> {
    crate::control::bin_dir().map(|d| d.join("titan-agentd")).filter(|p| p.is_file())
}

/// The app's client, when sessions should run in the daemon: its binary is
/// built and `TITAN_GPUI_AGENTD` isn't `0`. None: Claude runs as the app's
/// own child, as before.
pub fn shared() -> Option<Arc<DaemonClient>> {
    static SHARED: OnceLock<Option<Arc<DaemonClient>>> = OnceLock::new();
    SHARED
        .get_or_init(|| {
            if std::env::var("TITAN_GPUI_AGENTD").is_ok_and(|v| v == "0") {
                return None;
            }
            let executable = executable();
            let socket = socket_path();
            (executable.is_some() || std::env::var_os("TITAN_GPUI_AGENTD_SOCKET").is_some())
                .then(|| Arc::new(DaemonClient::new(socket, executable)))
        })
        .clone()
}

impl DaemonClient {
    pub fn new(socket: PathBuf, executable: Option<PathBuf>) -> Self {
        Self { socket, executable, inner: Mutex::new(Inner::default()) }
    }

    /// Connected, launching the daemon first if nothing answers.
    pub fn is_available(self: &Arc<Self>) -> bool {
        self.connection().is_some()
    }

    pub fn is_connected(&self) -> bool {
        self.inner.lock().unwrap().writer.is_some()
    }

    fn connection(self: &Arc<Self>) -> Option<mpsc::Sender<Vec<u8>>> {
        if let Some(w) = &self.inner.lock().unwrap().writer {
            return Some(w.clone());
        }
        let mut stream = UnixStream::connect(&self.socket).ok();
        if stream.is_none()
            && let Some(exe) = &self.executable
            && launch(exe, &self.socket)
        {
            // It binds its socket within a few milliseconds.
            for _ in 0..80 {
                std::thread::sleep(Duration::from_millis(25));
                if let Ok(s) = UnixStream::connect(&self.socket) {
                    stream = Some(s);
                    break;
                }
            }
        }
        let stream = stream?;
        self.adopt(stream)
    }

    fn adopt(self: &Arc<Self>, stream: UnixStream) -> Option<mpsc::Sender<Vec<u8>>> {
        let mut writer = stream.try_clone().ok()?;
        let reader = stream.try_clone().ok()?;
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        let connection = {
            let mut inner = self.inner.lock().unwrap();
            // Another thread connected meanwhile: use that one.
            if let Some(w) = &inner.writer {
                return Some(w.clone());
            }
            inner.connection += 1;
            inner.writer = Some(tx.clone());
            inner.stream = Some(stream);
            inner.connection
        };
        std::thread::Builder::new()
            .name("agentd-write".into())
            .spawn(move || {
                for frame in rx {
                    if writer.write_all(&frame).is_err() {
                        break;
                    }
                }
                // Let go (`disconnect`) or lost: what was sent went first.
                let _ = writer.shutdown(std::net::Shutdown::Both);
            })
            .ok()?;
        let this = Arc::downgrade(self);
        std::thread::Builder::new()
            .name("agentd-read".into())
            .spawn(move || {
                let mut reader = reader;
                let mut decoder = Decoder::default();
                let mut buffer = vec![0u8; 256 * 1024];
                loop {
                    let n = match reader.read(&mut buffer) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    let messages = decoder.feed(&buffer[..n]);
                    let Some(this) = this.upgrade() else { return };
                    for m in messages {
                        this.route(m);
                    }
                    if decoder.corrupt {
                        break;
                    }
                }
                if let Some(this) = this.upgrade() {
                    this.lost(connection);
                }
            })
            .ok()?;
        let _ = tx.send(Message::Hello { version: VERSION }.encode());
        Some(tx)
    }

    /// Messages for `id` go to `events`, tagged with `generation`.
    pub fn register(&self, id: Id, events: EventSender, generation: u64) {
        self.inner.lock().unwrap().handlers.insert(id, Handler { events, generation });
    }

    pub fn unregister(&self, id: Id) {
        self.inner.lock().unwrap().handlers.remove(&id);
    }

    /// False when there is no daemon to send to.
    pub fn send(self: &Arc<Self>, message: Message) -> bool {
        match self.connection() {
            Some(w) => w.send(message.encode()).is_ok(),
            None => false,
        }
    }

    /// Drop the connection, as quitting does: the sessions keep running,
    /// and nobody here hears about them any more.
    pub fn disconnect(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.connection += 1;
        inner.writer = None;
        inner.handlers.clear();
        // The writer thread closes it once what is queued has gone (a
        // message queued just before quitting still reaches the daemon).
        inner.stream = None;
    }

    /// The sessions the daemon keeps.
    pub fn list(self: &Arc<Self>) -> Vec<SessionInfo> {
        let (tx, rx) = mpsc::channel();
        self.inner.lock().unwrap().list_waiters.push(tx);
        if !self.send(Message::List) {
            return Vec::new();
        }
        rx.recv_timeout(Duration::from_secs(5)).unwrap_or_default()
    }

    fn route(&self, message: Message) {
        let (id, event, last) = match message {
            Message::Sessions(list) => {
                let waiters = std::mem::take(&mut self.inner.lock().unwrap().list_waiters);
                for w in waiters {
                    let _ = w.send(list.clone());
                }
                return;
            }
            Message::Output { id, data } => {
                let inner = self.inner.lock().unwrap();
                let Some(h) = inner.handlers.get(&id) else { return };
                for line in data.split(|&b| b == b'\n') {
                    if let Ok(value @ Value::Object(_)) = serde_json::from_slice::<Value>(line) {
                        let _ = h.events.unbounded_send(Tagged { generation: h.generation, event: ProcessEvent::Line(value) });
                    }
                }
                return;
            }
            Message::Stderr { id, data } => (id, ProcessEvent::Stderr(String::from_utf8_lossy(&data).into_owned()), false),
            Message::Sent { id, data } => match serde_json::from_slice::<Value>(data.strip_suffix(b"\n").unwrap_or(&data)) {
                Ok(v) => (id, ProcessEvent::Sent(v), false),
                Err(_) => return,
            },
            Message::Spawned { id, running, started_at, busy_since } => (id, ProcessEvent::Spawned { running, started_at, busy_since }, false),
            Message::CaughtUp { id } => (id, ProcessEvent::CaughtUp, false),
            Message::QueuedLine(q) => match serde_json::from_str::<Value>(&q.line) {
                Ok(line) => (q.id, ProcessEvent::Queued { item: q.item, line }, false),
                Err(_) => return,
            },
            Message::Flushed { id, item } => (id, ProcessEvent::Flushed(item), false),
            Message::Exited { id, status } => (id, ProcessEvent::Exited(status), true),
            Message::Failed { id: Some(id), reason } => (id, ProcessEvent::Failed(reason), true),
            _ => return,
        };
        let mut inner = self.inner.lock().unwrap();
        if let Some(h) = inner.handlers.get(&id) {
            let _ = h.events.unbounded_send(Tagged { generation: h.generation, event });
        }
        if last {
            inner.handlers.remove(&id);
        }
    }

    /// The daemon went away (crashed, or was killed): its Claude processes
    /// went with it, since their stdin closed. Every session is told.
    fn lost(&self, connection: u64) {
        let handlers = {
            let mut inner = self.inner.lock().unwrap();
            if inner.connection != connection {
                return;
            }
            inner.writer = None;
            inner.stream = None;
            for w in std::mem::take(&mut inner.list_waiters) {
                let _ = w.send(Vec::new());
            }
            std::mem::take(&mut inner.handlers)
        };
        for (_, h) in handlers {
            let _ = h.events.unbounded_send(Tagged { generation: h.generation, event: ProcessEvent::Exited(-1) });
        }
    }
}

/// Start the daemon detached: its own session, so no signal aimed at the
/// app's group reaches it, /dev/null for 0, 1 and 2, and nothing else of
/// the app's open.
pub fn launch(executable: &Path, socket: &Path) -> bool {
    let mut command = Command::new(executable);
    command.arg("--socket").arg(socket).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // SAFETY: only async-signal-safe calls between fork and exec.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            let max = libc::sysconf(libc::_SC_OPEN_MAX).clamp(256, 4096) as i32;
            for fd in 3..max {
                libc::close(fd);
            }
            Ok(())
        });
    }
    match command.spawn() {
        Ok(mut child) => {
            // Reaped when it leaves, so it never lingers as a zombie.
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            true
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_daemon_is_only_connected_to() {
        let own = Arc::new(DaemonClient::new(PathBuf::from("/tmp/own.sock"), Some(PathBuf::from("/bin/true"))));
        assert!(Arc::ptr_eq(&at(Path::new("/tmp/own.sock"), Some(own.clone())), &own));
        let other = at(Path::new("/tmp/other.sock"), Some(own));
        assert_eq!(other.socket, PathBuf::from("/tmp/other.sock"));
        assert!(other.executable.is_none(), "never launches another app's daemon");
        assert!(Arc::ptr_eq(&other, &at(Path::new("/tmp/other.sock"), None)), "one per socket");
    }
}
