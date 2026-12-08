//! `claude -p` as our own child, speaking stream-json over pipes.
//!
//! Nothing here runs on the caller's thread but `spawn` and queueing a
//! write: stdout is cut into lines and parsed as JSON on a reader thread
//! (a tool result can be one line of hundreds of kilobytes), stdin is
//! written on a writer thread (an image is megabytes, more than a pipe
//! holds), and the exit is noticed after the last line was read, so it
//! always arrives after the output.
//!
//! Every event carries the generation it was spawned with. A restart (model,
//! effort, permission mode) replaces the process, and the old one's last
//! output and exit arrive after the new one runs; the session drops them.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::channel::mpsc::UnboundedSender;
use serde_json::Value;

#[derive(Debug)]
pub enum ProcessEvent {
    /// One stdout line that was a JSON object.
    Line(Value),
    Stderr(String),
    Exited(i32),
    /// A resumed conversation's history, read from its transcript on a
    /// thread of its own, and its context use.
    History(Vec<crate::feed::FeedItem>, Option<i64>),
    // From titan-agentd (`agentd::client`), for a session it keeps:
    /// Attached: the process runs (or ran) since `started_at`, a turn since
    /// `busy_since` (Unix seconds). The log follows.
    Spawned { running: bool, started_at: f64, busy_since: Option<f64> },
    /// A line an earlier app wrote, replayed from the daemon's log.
    Sent(Value),
    /// A message still queued in the daemon for the turn's end.
    Queued { item: String, line: Value },
    /// The daemon sent a queued message as the turn ended.
    Flushed(String),
    /// The log is replayed; what follows is live.
    CaughtUp,
    /// The daemon couldn't start it, or no longer has it.
    Failed(String),
}

#[derive(Debug)]
pub struct Tagged {
    pub generation: u64,
    pub event: ProcessEvent,
}

pub type EventSender = UnboundedSender<Tagged>;

pub struct ClaudeProcess {
    writer: Option<mpsc::Sender<Vec<u8>>>,
    child: Arc<Mutex<Child>>,
    pub pid: u32,
}

impl ClaudeProcess {
    pub fn spawn(
        executable: &Path,
        args: &[String],
        env: &HashMap<String, String>,
        cwd: Option<&Path>,
        generation: u64,
        events: EventSender,
    ) -> std::io::Result<Self> {
        let mut command = Command::new(executable);
        command.args(args).env_clear().envs(env).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        if let Some(cwd) = cwd.filter(|c| c.is_dir()) {
            command.current_dir(cwd);
        }
        let mut child = command.spawn()?;
        let pid = child.id();
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let child = Arc::new(Mutex::new(child));

        let (writer, lines) = mpsc::channel::<Vec<u8>>();
        std::thread::Builder::new().name("claude-stdin".into()).spawn(move || {
            for line in lines {
                if stdin.write_all(&line).and_then(|_| stdin.flush()).is_err() {
                    break;
                }
            }
            // Dropping stdin closes it: claude -p ends after its turn.
        })?;

        let out_events = events.clone();
        let waiter = child.clone();
        std::thread::Builder::new().name("claude-stdout".into()).spawn(move || {
            let mut reader = BufReader::with_capacity(256 * 1024, stdout);
            let mut line = Vec::new();
            loop {
                line.clear();
                match reader.read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        if let Ok(value @ Value::Object(_)) = serde_json::from_slice::<Value>(&line) {
                            let _ = out_events.unbounded_send(Tagged { generation, event: ProcessEvent::Line(value) });
                        }
                    }
                }
            }
            let status = loop {
                if let Ok(Some(status)) = waiter.lock().unwrap().try_wait() {
                    break status;
                }
                std::thread::sleep(Duration::from_millis(20));
            };
            use std::os::unix::process::ExitStatusExt;
            let code = status.code().unwrap_or_else(|| 128 + status.signal().unwrap_or(0));
            let _ = out_events.unbounded_send(Tagged { generation, event: ProcessEvent::Exited(code) });
        })?;

        std::thread::Builder::new().name("claude-stderr".into()).spawn(move || {
            let mut reader = BufReader::new(stderr);
            let mut buffer = vec![0u8; 16 * 1024];
            while let Ok(n) = reader.read(&mut buffer) {
                if n == 0 {
                    break;
                }
                let text = String::from_utf8_lossy(&buffer[..n]).into_owned();
                let _ = events.unbounded_send(Tagged { generation, event: ProcessEvent::Stderr(text) });
            }
        })?;

        Ok(Self { writer: Some(writer), child, pid })
    }

    /// One JSON line to stdin, in order, without waiting.
    pub fn write(&self, value: &Value) -> bool {
        let Some(writer) = &self.writer else { return false };
        let mut line = serde_json::to_vec(value).unwrap_or_default();
        line.push(b'\n');
        writer.send(line).is_ok()
    }

    /// Close stdin and end it: SIGTERM, then SIGKILL if it lingers.
    pub fn terminate(&mut self) {
        self.writer = None;
        // Under the lock and only while it runs: the reader thread reaps it
        // under the same lock, so the pid can't have been reused.
        if let Ok(mut child) = self.child.lock()
            && matches!(child.try_wait(), Ok(None))
        {
            // SAFETY: signalling our own, unreaped child.
            unsafe { libc::kill(self.pid as libc::pid_t, libc::SIGTERM) };
        }
        let child = self.child.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(3));
            if let Ok(mut child) = child.lock()
                && matches!(child.try_wait(), Ok(None))
            {
                let _ = child.kill();
            }
        });
    }
}

impl Drop for ClaudeProcess {
    fn drop(&mut self) {
        if self.writer.is_some() {
            self.terminate();
        }
    }
}
