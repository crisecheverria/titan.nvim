//! Ending a session titan-agentd keeps, when nothing of it would be lost:
//! how a Space's moves to another Claude account (titand, Titan GPUI).

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::client::DaemonClient;
use super::wire::{Id, Message};
use crate::process::ProcessEvent;

/// Ends session `id` in the titan-agentd at `socket` unless it is at work:
/// a turn, a question waiting on the person, a message queued, a task in
/// the background. Whether nothing of it runs any more; false too when
/// titan-agentd takes longer than `wait` to tell of it, or then to end it.
///
/// Over a connection of its own: what titan-agentd still has to say here,
/// when it was too slow, never reaches whoever attaches next.
pub fn end_if_idle(socket: &Path, id: Id, wait: Duration) -> bool {
    let daemon = Arc::new(DaemonClient::new(socket.to_path_buf(), None));
    // No titan-agentd: what it kept went with it.
    if !daemon.is_available() {
        return true;
    }
    let ended = end(&daemon, id, wait);
    daemon.disconnect();
    ended
}

fn end(daemon: &Arc<DaemonClient>, id: Id, wait: Duration) -> bool {
    let (tx, mut rx) = futures::channel::mpsc::unbounded();
    daemon.register(id, tx, 0);
    if !daemon.send(Message::Attach { id }) {
        return false;
    }
    let mut work = Work::default();
    let mut ending = false;
    let mut until = Instant::now() + wait;
    while Instant::now() < until {
        let Ok(told) = rx.try_recv() else {
            std::thread::sleep(Duration::from_millis(5));
            continue;
        };
        match told.event {
            ProcessEvent::Exited(_) | ProcessEvent::Spawned { running: false, .. } => return true,
            // Not kept there any more, unless another app took it.
            ProcessEvent::Failed(why) => return why == "no such session",
            ProcessEvent::CaughtUp if work.going_on() => return false,
            ProcessEvent::CaughtUp => {
                ending = daemon.send(Message::Close { id });
                until = Instant::now() + wait;
            }
            event if !ending => work.take(&event),
            _ => {}
        }
    }
    false
}

/// What a session is in the middle of, read from what titan-agentd kept.
#[derive(Default)]
struct Work {
    /// A message it hasn't answered yet, as titan-agentd counts them.
    owed: bool,
    /// Writing, since its last result.
    turn: bool,
    queued: bool,
    background: bool,
    questions: Vec<String>,
}

impl Work {
    fn going_on(&self) -> bool {
        self.owed || self.turn || self.queued || self.background || !self.questions.is_empty()
    }

    fn take(&mut self, event: &ProcessEvent) {
        let line = match event {
            ProcessEvent::Spawned { busy_since, .. } => {
                self.owed = busy_since.is_some();
                return;
            }
            ProcessEvent::Queued { .. } => {
                self.queued = true;
                return;
            }
            ProcessEvent::Line(line) | ProcessEvent::Sent(line) => line,
            _ => return,
        };
        let id = |v: &Value| v.as_str().map(String::from);
        match (line["type"].as_str(), line["subtype"].as_str()) {
            // Turns Claude starts by itself (a background task ended) too.
            (Some("assistant"), _) if line["parent_tool_use_id"].is_null() => self.turn = true,
            (Some("result"), _) => self.turn = false,
            (Some("system"), Some("background_tasks_changed")) => self.background = line["tasks"].as_array().is_some_and(|t| !t.is_empty()),
            (Some("control_request"), _) if line["request"]["subtype"] == "can_use_tool" => self.questions.extend(id(&line["request_id"])),
            (Some("control_response"), _) => self.questions.retain(|q| Some(q) != id(&line["response"]["request_id"]).as_ref()),
            (Some("control_cancel_request"), _) => self.questions.retain(|q| Some(q) != id(&line["request_id"]).as_ref()),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_session_at_work_is_seen() {
        let work = |events: &[ProcessEvent]| {
            let mut w = Work::default();
            events.iter().for_each(|e| w.take(e));
            w.going_on()
        };
        let line = |v: Value| ProcessEvent::Line(v);
        let spawned = |busy_since| ProcessEvent::Spawned { running: true, started_at: 1., busy_since };
        let (said, result) = (json!({ "type": "assistant", "parent_tool_use_id": null }), json!({ "type": "result" }));
        assert!(!work(&[spawned(None), line(said.clone()), line(result.clone())]));
        assert!(work(&[spawned(Some(2.)), line(said.clone()), line(result.clone())]), "a message not answered yet");
        assert!(work(&[spawned(None), line(result.clone()), line(said)]), "a turn of Claude's own");
        assert!(work(&[spawned(None), ProcessEvent::Queued { item: "q".into(), line: json!({}) }]));
        let tasks = |t: Value| line(json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": t }));
        assert!(work(&[tasks(json!([{ "task_id": "a" }])), line(result.clone())]), "a subagent in the background");
        assert!(!work(&[tasks(json!([{ "task_id": "a" }])), tasks(json!([])), line(result)]));
        let asks = line(json!({ "type": "control_request", "request_id": "r", "request": { "subtype": "can_use_tool" } }));
        assert!(work(std::slice::from_ref(&asks)), "a question waiting");
        assert!(!work(&[asks, ProcessEvent::Sent(json!({ "type": "control_response", "response": { "request_id": "r" } }))]));
    }

    #[test]
    fn an_agentd_that_never_answers_is_not_waited_for() {
        let socket = std::env::temp_dir().join(format!("titan-mute-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&socket);
        // Connected to, and nothing said back: as one stopped.
        let mute = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let asked = Instant::now();
        assert!(!end_if_idle(&socket, Id::random(), Duration::from_millis(200)), "it may still run");
        assert!(asked.elapsed() < Duration::from_secs(2), "{:?}", asked.elapsed());
        drop(mute);
        let _ = std::fs::remove_file(&socket);
        assert!(end_if_idle(&socket, Id::random(), Duration::from_millis(200)), "none there: nothing runs");
    }
}
