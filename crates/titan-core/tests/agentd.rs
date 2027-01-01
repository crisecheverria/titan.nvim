//! Sessions in titan-agentd against the fake `claude` (Swift's
//! `titan-probe agentd`, without the network): a session keeps working
//! while the app is gone, and the next app rebuilds its feed (a permission
//! prompt still waiting included), sees what finished or was queued
//! meanwhile, and carries on in the same process. An idle one nobody
//! watched is let go and resumes from its transcript instead.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::channel::mpsc::UnboundedReceiver;
use titan_core::agentd::client::DaemonClient;
use titan_core::agentd::server;
use titan_core::feed::ItemKind;
use titan_core::process::Tagged;
use titan_core::session::{AgentSession, PermissionAnswer, PermissionMode, SessionEvent};
use titan_core::ClaudeHome;

struct Rig {
    dir: PathBuf,
    project: PathBuf,
    home: ClaudeHome,
    socket: PathBuf,
    log: PathBuf,
}

fn rig(name: &str, idle: Duration) -> Rig {
    let dir = PathBuf::from(format!("/tmp/tad-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let project = dir.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let home = ClaudeHome::at(dir.join("claude"));
    home.trust(&project).unwrap();
    let socket = dir.join("d.sock");
    let s = socket.clone();
    std::thread::spawn(move || server::run_with(&s, idle));
    let deadline = Instant::now() + Duration::from_secs(5);
    while std::os::unix::net::UnixStream::connect(&socket).is_err() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    Rig { log: dir.join("log.jsonl"), dir, project, home, socket }
}

struct App {
    session: AgentSession,
    rx: UnboundedReceiver<Tagged>,
    client: Arc<DaemonClient>,
    events: Vec<SessionEvent>,
}

impl Rig {
    /// An app's Claude pane, with a connection of its own to the daemon.
    fn app(&self, mode: &str, delay_ms: u64) -> App {
        let client = Arc::new(DaemonClient::new(self.socket.clone(), None));
        let mut session = AgentSession::new(Some(self.project.clone()), None, self.home.clone());
        session.executable = Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake_claude.py"));
        session.env.insert("FAKE_LOG".into(), self.log.to_string_lossy().into());
        session.env.insert("FAKE_MODE".into(), mode.into());
        session.env.insert("FAKE_DELAY".into(), delay_ms.to_string());
        session.daemon = Some(client.clone());
        let rx = session.take_receiver().unwrap();
        App { session, rx, client, events: Vec::new() }
    }

    fn spawns(&self) -> usize {
        std::fs::read_to_string(&self.log).unwrap_or_default().lines().filter(|l| l.contains("\"argv\"")).count()
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl App {
    fn until(&mut self, secs: f64, done: impl Fn(&AgentSession) -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs_f64(secs);
        loop {
            while let Ok(e) = self.rx.try_recv() {
                self.session.receive(e);
            }
            self.events.extend(self.session.take_events());
            if done(&self.session) {
                return true;
            }
            if Instant::now() > deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The app quits: the connection goes, the session is let go.
    fn quit(self) -> titan_core::agentd::Id {
        let id = self.session.daemon_id().expect("runs in the daemon");
        self.client.disconnect();
        drop(self.session);
        id
    }

    fn users(&self) -> Vec<String> {
        self.session.items.iter().filter_map(|i| if let ItemKind::User(t) = &i.kind { Some(t.clone()) } else { None }).collect()
    }

    fn replies(&self) -> String {
        self.session.items.iter().filter_map(|i| if let ItemKind::Assistant(t) = &i.kind { Some(t.as_str()) } else { None }).collect::<Vec<_>>().join(" | ")
    }
}

fn idle(s: &AgentSession) -> bool {
    !s.in_turn() && s.queued.is_empty()
}

#[test]
fn turns_go_on_with_the_app_closed_and_the_next_app_picks_them_up() {
    let rig = rig("turns", Duration::from_secs(600));
    let mut a = rig.app("turns", 300);
    a.session.start(true);
    assert!(a.session.runs_in_daemon(), "a session runs in titan-agentd");
    a.session.send("hello", Vec::new());
    assert!(a.until(10., |s| idle(s) && !s.items.is_empty()) && a.replies().contains("reply to hello"), "{}", a.replies());

    // A long turn, a message queued behind it, and the app quits.
    a.session.env.clear();
    a.session.send("long one", Vec::new());
    a.session.queue("after", Vec::new());
    assert_eq!(a.session.queued.len(), 1);
    let id = a.quit();
    std::thread::sleep(Duration::from_millis(1500));

    let mut b = rig.app("turns", 300);
    b.session.reattach(id);
    assert!(b.session.catching_up(), "what comes first was said before");
    assert!(
        b.until(10., |s| idle(s) && !s.catching_up() && s.items.iter().filter(|i| matches!(i.kind, ItemKind::Assistant(_))).count() >= 3),
        "replies: {} queued: {}",
        b.replies(),
        b.session.queued.len()
    );
    assert_eq!(b.users(), ["hello", "long one", "after"], "each turn once, in order");
    assert!(b.replies().contains("reply to after"), "the queued message went in with the app closed: {}", b.replies());
    assert_eq!(b.session.daemon_id(), Some(id), "the same process");

    b.session.send("more", Vec::new());
    assert!(b.until(10., |s| idle(s) && s.items.iter().any(|i| matches!(&i.kind, ItemKind::Assistant(t) if t.contains("reply to more")))));
    assert_eq!(rig.spawns(), 1, "never restarted");

    // A message queued live goes in as its own turn when the daemon flushes it.
    b.session.send("first", Vec::new());
    b.session.queue("second", Vec::new());
    assert!(b.until(10., |s| idle(s) && s.items.iter().any(|i| matches!(&i.kind, ItemKind::Assistant(t) if t == "reply to second"))), "{}", b.replies());

    b.session.close();
    assert!(b.until(5., |s| s.exit_status.is_some()), "closing the pane ends it in the daemon");
}

#[test]
fn a_prompt_still_waiting_is_there_after_a_restart() {
    let rig = rig("prompt", Duration::from_secs(600));
    let mut a = rig.app("yolo", 0);
    a.session.permission_mode = PermissionMode::Ask;
    a.session.start(true);
    a.session.send("write it", Vec::new());
    assert!(a.until(10., |s| s.pending_request().is_some()));
    let id = a.quit();

    let mut b = rig.app("yolo", 0);
    b.session.permission_mode = PermissionMode::Ask;
    b.session.reattach(id);
    assert!(b.until(10., |s| s.pending_request().is_some() && !s.items.is_empty()));
    assert!(b.events.iter().any(|e| matches!(e, SessionEvent::Waiting(_))), "which says so: {:?}", b.events);
    assert_eq!(b.users(), ["write it"]);
    let request = b.session.pending_request().unwrap().id.clone();
    b.session.answer(&request, PermissionAnswer::Allow);
    assert!(b.until(10., |s| !s.in_turn()), "answering it ends the same turn");

    // Asked again with nobody there; a YOLO pane answers it on attach.
    b.session.send("again", Vec::new());
    assert!(b.until(10., |s| s.pending_request().is_some()));
    let id = b.quit();
    let mut c = rig.app("yolo", 0);
    c.session.permission_mode = PermissionMode::Full;
    c.session.reattach(id);
    assert!(c.until(10., |s| !s.items.is_empty() && !s.in_turn() && s.pending_request().is_none()), "{:?}", c.session.state);
    c.session.close();
}

#[test]
fn an_idle_session_nobody_watched_is_let_go_and_resumes() {
    let rig = rig("idle", Duration::from_millis(500));
    let mut a = rig.app("turns", 100);
    a.session.start(true);
    a.session.send("epsilon", Vec::new());
    assert!(a.until(10., |s| idle(s) && !s.items.is_empty()));
    let id = a.quit();
    std::thread::sleep(Duration::from_secs(3));

    let mut b = rig.app("turns", 100);
    b.session.reattach(id);
    assert!(b.until(5., |s| !s.is_alive() && s.daemon_id().is_none()), "the daemon let it go");
    b.session.send("zeta", Vec::new());
    assert!(b.until(10., |s| idle(s) && s.items.iter().any(|i| matches!(&i.kind, ItemKind::Assistant(t) if t.contains("zeta")))));
    b.session.close();
}
