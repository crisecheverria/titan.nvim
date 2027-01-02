//! The session against a fake `claude` (`fake_claude.py`), as Swift Titan's
//! titan-probe checks it: auto mode, YOLO, queue vs steer, interrupt,
//! restarts, exits, trust and resume. No window, no network.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use futures::channel::mpsc::UnboundedReceiver;
use serde_json::{Value, json};
use titan_core::feed::{ItemKind, RequestStatus};
use titan_core::process::Tagged;
use titan_core::session::{AgentSession, AgentState, PermissionAnswer, PermissionMode, SessionEvent};
use titan_core::ClaudeHome;

struct Harness {
    session: AgentSession,
    rx: UnboundedReceiver<Tagged>,
    dir: PathBuf,
    log: PathBuf,
}

fn fake() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake_claude.py")
}

fn harness(name: &str, mode: &str, delay_ms: u64) -> Harness {
    harness_with(name, mode, delay_ms, true, None)
}

fn harness_with(name: &str, mode: &str, delay_ms: u64, trusted: bool, resume: Option<&str>) -> Harness {
    let dir = std::env::temp_dir().join(format!("titan-core-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let project = dir.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let home = ClaudeHome::at(dir.join("claude"));
    if trusted {
        home.trust(&project).unwrap();
    }
    let log = dir.join("log.jsonl");
    let mut session = AgentSession::new(Some(project), resume.map(String::from), home);
    session.executable = Some(fake());
    session.env.insert("FAKE_LOG".into(), log.to_string_lossy().into());
    session.env.insert("FAKE_MODE".into(), mode.into());
    session.env.insert("FAKE_DELAY".into(), delay_ms.to_string());
    let rx = session.take_receiver().unwrap();
    Harness { session, rx, dir, log }
}

impl Harness {
    fn pump(&mut self) {
        while let Ok(event) = self.rx.try_recv() {
            self.session.receive(event);
        }
    }

    /// Hand over output until `done`, or give up after `secs`.
    /// Whether `done` holds within `secs`. Generous on purpose: it returns
    /// as soon as `done` holds, and a fake claude starts slowly when the
    /// whole workspace's tests run at once.
    fn until(&mut self, secs: f64, done: impl Fn(&AgentSession) -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs_f64(secs);
        loop {
            self.pump();
            if done(&self.session) {
                return true;
            }
            if Instant::now() > deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn wait(&mut self, ms: u64) {
        let _ = self.until(ms as f64 / 1000., |_| false);
    }

    fn logged(&self) -> Vec<Value> {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    fn argv(&self, n: usize) -> Vec<String> {
        self.logged()
            .iter()
            .filter_map(|v| v["argv"].as_array().map(|a| a.iter().map(|s| s.as_str().unwrap().to_string()).collect()))
            .nth(n)
            .unwrap_or_default()
    }

    /// The `n`th spawn's arguments, once it has started.
    fn argv_wait(&mut self, n: usize) -> Vec<String> {
        let deadline = Instant::now() + Duration::from_secs(20);
        while self.argv(n).is_empty() && Instant::now() < deadline {
            self.wait(20);
        }
        self.argv(n)
    }

    fn sent_users(&self) -> Vec<String> {
        self.logged()
            .iter()
            .filter(|v| v["type"] == "user")
            .map(|v| v["message"]["content"].as_array().unwrap().iter().filter_map(|b| b["text"].as_str()).collect())
            .collect()
    }

    fn replies(&self) -> String {
        self.session
            .items
            .iter()
            .filter_map(|i| if let ItemKind::Assistant(t) = &i.kind { Some(t.as_str()) } else { None })
            .collect::<Vec<_>>()
            .join(" | ")
    }

    fn users(&self) -> usize {
        self.session.items.iter().filter(|i| matches!(i.kind, ItemKind::User(_))).count()
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.session.close();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn flag(argv: &[String], name: &str) -> Option<String> {
    argv.iter().position(|a| a == name).and_then(|i| argv.get(i + 1)).cloned()
}

#[test]
fn auto_mode_blocked_action_is_allowed_and_retried() {
    let mut h = harness("auto", "auto", 0);
    h.session.start(true);
    let deadline = Instant::now() + Duration::from_secs(20);
    while h.argv(0).is_empty() && Instant::now() < deadline {
        h.wait(20);
    }
    let started = h.argv(0);
    assert_eq!(flag(&started, "--permission-mode").as_deref(), Some("auto"), "{started:?}");
    assert_eq!(flag(&started, "--permission-prompt-tool").as_deref(), Some("stdio"));
    assert!(started.contains(&"--replay-user-messages".to_string()));

    h.session.send("push it", vec![]);
    let blocked = |s: &AgentSession| s.items.iter().find_map(|i| if let ItemKind::AutoBlocked(a) = &i.kind { Some((i.id, a.clone())) } else { None });
    assert!(h.until(20., |s| blocked(s).is_some() && !s.in_turn()), "a classifier refusal shows as a blocked card");
    let (id, card) = blocked(&h.session).unwrap();
    assert_eq!(card.what, "git push --force origin main");
    assert_eq!(card.reason.as_deref(), Some("Git Destructive"));
    assert!(!h.session.items.iter().any(|i| matches!(i.kind, ItemKind::PermissionDenied { .. })), "no generic denied card");

    h.session.allow_blocked(id, false);
    let deadline = Instant::now() + Duration::from_secs(20);
    while h.sent_users().len() < 2 && Instant::now() < deadline {
        h.wait(20);
    }
    let flags = h.logged().into_iter().find(|v| v["request"]["subtype"] == "apply_flag_settings").expect("apply_flag_settings sent");
    assert_eq!(flags["request"]["settings"]["permissions"]["allow"], serde_json::json!(["Bash(git push --force origin main)"]));
    assert!(h.sent_users().last().unwrap().contains("git push --force origin main"), "then asks Claude to try again");
    assert!(matches!(&h.session.items.iter().find(|i| i.id == id).unwrap().kind, ItemKind::AutoBlocked(a) if a.allowed));

    // A restart keeps what was allowed, and the conversation.
    h.until(20., |s| !s.in_turn());
    h.session.set_permission_mode(PermissionMode::Ask);
    let deadline = Instant::now() + Duration::from_secs(20);
    while h.argv_wait(1).is_empty() && Instant::now() < deadline {
        h.wait(20);
    }
    let again = h.argv_wait(1);
    assert!(flag(&again, "--settings").unwrap_or_default().contains("git push --force origin main"), "{again:?}");
    assert_eq!(flag(&again, "--permission-mode").as_deref(), Some("manual"));
    assert_eq!(flag(&again, "--resume").as_deref(), Some("fake-session"));
}

fn yolo_run(mode: PermissionMode) -> (Vec<Value>, Option<RequestStatus>, AgentState) {
    let mut h = harness(&format!("yolo-{mode:?}"), "yolo", 0);
    h.session.permission_mode = mode;
    h.session.start(true);
    h.session.send("go", vec![]);
    h.until(20., |s| !s.in_turn() || s.pending_request().is_some());
    h.wait(300);
    let status = h.session.items.iter().find_map(|i| if let ItemKind::PermissionRequest(r) = &i.kind { Some(r.status) } else { None });
    let answers = h.logged().into_iter().filter(|v| v["type"] == "control_response").collect();
    (answers, status, h.session.state.clone())
}

#[test]
fn yolo_answers_what_claude_still_asks() {
    let (answers, status, _) = yolo_run(PermissionMode::Full);
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0]["response"]["response"]["behavior"], "allow");
    assert_eq!(status, Some(RequestStatus::Allowed));

    let (answers, status, state) = yolo_run(PermissionMode::Ask);
    assert!(answers.is_empty(), "in ask first the request waits for the person");
    assert_eq!(status, Some(RequestStatus::Pending));
    assert!(matches!(state, AgentState::Blocked(_)));
}

/// How a guarded session took a browser call Claude asked about: its
/// answers, and whether it waits for the person.
fn browser_run(name: &str, mode: PermissionMode, tool: Value) -> (Harness, Vec<Value>, bool) {
    let mut h = harness(name, "yolo", 0);
    h.session.env.insert("FAKE_TOOL".into(), tool.to_string());
    h.session.guards_browser = true;
    h.session.permission_mode = mode;
    h.session.start(true);
    h.session.send("go", vec![]);
    h.until(20., |s| !s.in_turn() || s.pending_request().is_some());
    h.wait(300);
    let answers = h.logged().into_iter().filter(|v| v["type"] == "control_response").collect();
    let waits = h.session.pending_request().is_some();
    (h, answers, waits)
}

#[test]
fn a_browser_click_waits_for_the_person_in_every_mode() {
    let click = json!({"tool_name": "mcp__claude-in-chrome__computer", "input": {"action": "left_click", "coordinate": [1, 2]}});
    for mode in [PermissionMode::Ask, PermissionMode::Auto, PermissionMode::Full] {
        let (h, answers, waits) = browser_run(&format!("click-{mode:?}"), mode, click.clone());
        assert!(answers.is_empty() && waits, "{mode:?}: {answers:?}");
        assert!(h.session.pending_request().unwrap().suggestion.is_none(), "no always");
        // Claude Code is told to ask, in its settings.
        let argv = h.logged().into_iter().find_map(|v| v["argv"].as_array().cloned()).unwrap();
        let at = argv.iter().position(|a| a == "--settings").unwrap();
        let settings: Value = serde_json::from_str(argv[at + 1].as_str().unwrap()).unwrap();
        assert_eq!(settings["permissions"]["ask"], json!(titan_core::chrome::ASK_RULES));
    }
}

#[test]
fn a_browser_look_is_answered_without_the_person() {
    let look = json!({"tool_name": "mcp__claude-in-chrome__computer", "input": {"action": "screenshot", "tabId": 1}});
    let (_, answers, waits) = browser_run("look", PermissionMode::Ask, look);
    assert!(!waits && answers.len() == 1, "{answers:?}");
    assert_eq!(answers[0]["response"]["response"]["behavior"], "allow");
}

#[test]
fn a_click_waiting_as_yolo_starts_is_not_allowed() {
    let click = json!({"tool_name": "mcp__benji-chrome__click", "input": {"uid": "1", "command": "take a screenshot"}});
    let (mut h, _, _) = browser_run("click-then-yolo", PermissionMode::Ask, click);
    let shown = h.session.pending_request().unwrap().request();
    assert!(!shown.contains("run take a screenshot"), "its input can't pass for a command: {shown}");
    h.session.set_permission_mode(PermissionMode::Full);
    h.until(20., |s| s.pending_request().is_some());
    h.wait(300);
    assert!(!h.logged().iter().any(|v| v["response"]["response"]["behavior"] == "allow"), "asked again, or let go; never allowed");
}

#[test]
fn an_address_opens_unasked_until_something_was_done_there() {
    let open = json!({"tool_name": "mcp__benji-chrome__new_page", "input": {"url": "https://example.com"}});
    let (mut h, answers, waits) = browser_run("opens", PermissionMode::Full, open.clone());
    assert!(!waits && answers.len() == 1, "{answers:?}");
    // A click the person allows, in the same Chrome.
    let ask = |id: &str, tool: &Value| {
        let mut request = tool.clone();
        request["subtype"] = json!("can_use_tool");
        titan_core::process::ProcessEvent::Line(json!({"type": "control_request", "request_id": id, "request": request}))
    };
    let generation = 1; // its first process
    h.session.receive(Tagged { generation, event: ask("c", &json!({"tool_name": "mcp__benji-chrome__click", "input": {"uid": "1"}})) });
    h.session.answer("c", PermissionAnswer::Allow);
    h.session.receive(Tagged { generation, event: ask("o", &open) });
    assert_eq!(h.session.pending_request().map(|r| r.id.as_str()), Some("o"), "it may be signed in since");
}

#[test]
fn answering_a_prompt_allows_or_denies() {
    let mut h = harness("answer", "yolo", 0);
    h.session.permission_mode = PermissionMode::Ask;
    h.session.start(true);
    h.session.send("go", vec![]);
    assert!(h.until(20., |s| s.pending_request().is_some()));
    assert!(h.session.take_events().iter().any(|e| matches!(e, SessionEvent::Waiting(t) if t.contains("multi_grep"))));
    let id = h.session.pending_request().unwrap().id.clone();
    h.session.answer(&id, PermissionAnswer::Deny);
    assert_eq!(h.session.state, AgentState::Working);
    assert!(h.until(20., |s| !s.in_turn()), "the turn ends once answered");
    let answer = h.logged().into_iter().find(|v| v["type"] == "control_response").unwrap();
    assert_eq!(answer["response"]["response"]["behavior"], "deny");
}

#[test]
fn queue_waits_for_the_turn_and_runs_as_its_own() {
    let mut h = harness("queue", "turns", 400);
    h.session.start(true);
    h.session.queue("one", vec![]);
    assert!(h.session.queued.is_empty() && h.session.in_turn(), "queued with nothing running, it goes straight in");
    assert!(h.until(20., |s| !s.in_turn()));

    h.session.send("two", vec![]);
    h.session.queue("kappa", vec![]);
    assert_eq!(h.session.queued.len(), 1, "queued during a turn, it waits");
    assert!(h.until(20., |s| !s.in_turn() && s.queued.is_empty() && s.items.iter().any(|i| matches!(&i.kind, ItemKind::Assistant(t) if t.contains("kappa")))));
    assert!(h.replies().contains("reply to two |"), "{}", h.replies());
    assert!(h.replies().contains("reply to kappa"), "as a turn of its own: {}", h.replies());
    assert_eq!(h.users(), 3, "each message is one turn in the feed");
    assert_eq!(h.session.state, AgentState::Done);
    assert!(h.session.streaming.is_empty());
}

#[test]
fn a_background_task_ending_mid_turn_does_not_end_it() {
    // Claude Code echoes the task's notification as it would a message;
    // Titan sent none, so the turn it lands in still runs to its result.
    let mut h = harness("notice", "turns", 600);
    h.session.start(true);
    h.session.send("start a background task", vec![]);
    h.wait(250);
    assert!(h.session.in_turn(), "still working after the notification");
    assert!(h.until(20., |s| !s.in_turn()));
    assert_eq!(h.session.state, AgentState::Done);
    h.session.send("again", vec![]);
    assert!(h.session.in_turn(), "the next message is owed its own result");
    assert!(h.until(20., |s| !s.in_turn()));
    assert!(h.replies().contains("reply to again"), "{}", h.replies());
}

#[test]
fn return_during_a_turn_steers_it() {
    let mut h = harness("steer", "turns", 500);
    h.session.start(true);
    h.session.send("count", vec![]);
    let started = h.session.turn_started_at;
    h.wait(150);
    h.session.send("also lambda", vec![]);
    assert!(h.session.in_turn(), "a steering message keeps the turn running");
    assert_eq!(h.session.turn_started_at, started, "without restarting its clock");
    assert!(h.until(20., |s| !s.in_turn()));
    assert!(h.replies().contains("reply to count + also lambda"), "the turn takes it in: {}", h.replies());
    h.wait(700);
    assert!(!h.session.in_turn(), "and no result is still owed");
    assert_eq!(h.session.state, AgentState::Done);
}

#[test]
fn slash_commands_are_owed_results_not_echoes() {
    let mut h = harness("slash", "turns", 300);
    h.session.start(true);
    h.session.send("hello", vec![]);
    h.wait(50);
    h.session.send("/compact", vec![]);
    assert!(h.until(20., |s| s.items.iter().any(|i| matches!(&i.kind, ItemKind::Assistant(t) if t == "reply to hello"))));
    h.pump();
    assert!(h.session.in_turn(), "the command's result is still to come");
    assert!(h.until(20., |s| !s.in_turn()));
    assert!(h.replies().contains("reply to /compact"));
    assert!(h.session.commands.iter().any(|c| c.name == "compact"), "commands come from initialize");
    assert!(h.session.commands.iter().any(|c| c.name == "handoff" && c.is_titans));
}

#[test]
fn interrupt_stops_without_error_and_keeps_the_queue() {
    let mut h = harness("interrupt", "turns", 3000);
    h.session.start(true);
    h.session.send("long", vec![]);
    h.wait(100);
    h.session.queue("kappa", vec![]);
    h.session.interrupt();
    assert!(h.until(20., |s| !s.in_turn()), "a stopped turn ends");
    assert_eq!(h.session.state, AgentState::Done, "as a stop, not an error");
    assert!(h.session.is_alive(), "and Claude keeps running");
    h.wait(300);
    assert_eq!(h.session.queued.len(), 1, "stopping keeps the queue");
    let id = h.session.queued[0].id;
    h.session.remove_queued(id);

    h.session.env.insert("FAKE_DELAY".into(), "0".into());
    h.session.send("omega", vec![]);
    assert!(h.until(30., |s| !s.in_turn() && s.state == AgentState::Done));
    assert!(h.replies().contains("omega"), "the next message runs: {}", h.replies());
}

/// A lean pane as Titan starts one, with what it would be full.
fn lean(h: &mut Harness) {
    h.session.profile = titan_core::PaneProfile::Lean;
    h.session.extra_args = vec!["--tools".into(), "Bash,Read".into(), "--strict-mcp-config".into()];
    h.session.base_prompt = Some("lean prompt".into());
    h.session.full_launch = Some(titan_core::session::FullLaunch {
        extra_args: vec!["--allowedTools".into(), "mcp__titan__titan_manual".into()],
        base_prompt: None,
        system_prompt: "full prompt".into(),
    });
}

#[test]
fn a_lean_first_message_naming_a_ticket_starts_full() {
    let mut h = harness("lean-ticket", "turns", 50);
    lean(&mut h);
    h.session.send("pick up ABC-429 where we left it", vec![]);
    let argv = h.argv_wait(0);
    assert!(!argv.contains(&"--strict-mcp-config".to_string()), "no lean tools: {argv:?}");
    assert!(argv.contains(&"--allowedTools".to_string()));
    assert_eq!(h.session.profile, titan_core::PaneProfile::Full);
    assert!(h.session.items.iter().any(|i| matches!(&i.kind, ItemKind::Notice(t) if t.starts_with("Started with every tool"))));
    assert!(h.until(20., |s| !s.in_turn()));

    // Its Claude already up and waiting, as a new pane's is.
    let mut h = harness("lean-warm", "turns", 50);
    lean(&mut h);
    h.session.start(true);
    assert!(h.argv_wait(0).contains(&"--strict-mcp-config".to_string()), "started lean");
    h.session.send("read the Jira comments", vec![]);
    let again = h.argv_wait(1);
    assert!(!again.contains(&"--strict-mcp-config".to_string()), "replaced by a full one: {again:?}");
    assert_eq!(flag(&again, "--resume"), None, "a new conversation still");
    assert_eq!(h.session.items.iter().filter(|i| matches!(&i.kind, ItemKind::Notice(t) if t.contains("every tool"))).count(), 1, "said once");
    assert!(h.until(20., |s| !s.in_turn()));
    assert!(h.replies().contains("reply to read the Jira comments"), "{}", h.replies());
}

#[test]
fn a_lean_pane_goes_full_on_the_same_conversation() {
    let mut h = harness("lean-full", "turns", 50);
    lean(&mut h);
    h.session.send("fix the parser", vec![]);
    assert!(h.argv_wait(0).contains(&"--strict-mcp-config".to_string()), "a plain task stays lean");
    assert!(h.until(20., |s| !s.in_turn()));
    assert!(h.session.go_full(), "it has a full launch to become");
    let again = h.argv_wait(1);
    assert!(!again.contains(&"--strict-mcp-config".to_string()) && again.contains(&"--allowedTools".to_string()), "{again:?}");
    assert_eq!(flag(&again, "--resume").as_deref(), Some("fake-session"), "the same conversation");
    assert!(!h.session.go_full(), "and only once");
    h.session.send("carry on", vec![]);
    assert!(h.until(20., |s| !s.in_turn()));
    assert!(h.replies().contains("reply to carry on"), "{}", h.replies());
}

#[test]
fn model_picked_mid_turn_applies_at_the_end_with_one_restart() {
    let mut h = harness("model", "turns", 400);
    h.session.start(true);
    h.session.send("one", vec![]);
    h.wait(50);
    h.session.set_model("haiku");
    assert_eq!(h.session.pending_model.as_deref(), Some("haiku"), "waits for the turn");
    assert!(h.until(20., |s| !s.in_turn() && s.pending_model.is_none()));
    h.wait(200);
    let again = h.argv_wait(1);
    assert_eq!(flag(&again, "--model").as_deref(), Some("haiku"), "{again:?}");
    assert_eq!(flag(&again, "--resume").as_deref(), Some("fake-session"));
    assert!(h.session.items.iter().any(|i| matches!(&i.kind, ItemKind::Notice(t) if t == "Switched to Haiku.")));
}

#[test]
fn a_restart_mid_turn_ignores_the_old_process_and_carries_on() {
    let mut h = harness("restart", "turns", 600);
    h.session.start(true);
    h.session.send("first", vec![]);
    assert!(h.until(20., |s| s.model.is_some()), "Claude reported in");
    h.wait(100);
    h.session.set_permission_mode(PermissionMode::Full);
    assert!(h.session.in_turn(), "the carry-on message runs in the new process");
    assert!(h.until(20., |s| !s.in_turn()));
    h.wait(800);
    assert!(!h.replies().contains("reply to first"), "the old process's output never lands: {}", h.replies());
    assert!(h.replies().contains("Carry on with what you were doing"), "{}", h.replies());
    assert_eq!(flag(&h.argv_wait(1), "--permission-mode").as_deref(), Some("bypassPermissions"), "{:?} {:?}", h.logged(), h.session.items.iter().map(|i| format!("{:?}", i.kind)).collect::<Vec<_>>());
    assert!(!h.session.in_turn());
}

#[test]
fn claude_exiting_is_resumed_by_the_next_message() {
    let mut h = harness("exit", "turns", 0);
    h.session.start(true);
    h.session.send("exit now", vec![]);
    assert!(h.until(20., |s| !s.is_alive()));
    assert_eq!(h.session.state, AgentState::Error("claude exited 3".into()));
    assert!(!h.session.in_turn());
    h.session.send("again", vec![]);
    assert!(h.session.is_alive(), "the next message starts Claude again");
    assert!(h.until(20., |s| !s.in_turn() && s.state == AgentState::Done));
    assert_eq!(flag(&h.argv_wait(1), "--resume").as_deref(), Some("fake-session"), "in the same conversation");
}

#[test]
fn an_untrusted_folder_asks_before_starting() {
    let mut h = harness_with("trust", "turns", 0, false, None);
    h.session.start(true);
    assert!(h.session.needs_trust);
    assert!(!h.session.is_alive());
    assert!(matches!(h.session.items[0].kind, ItemKind::TrustRequest(_)));
    h.session.send("hello", vec![]);
    assert!(!h.session.is_alive(), "nothing starts untrusted");
    h.session.trust_and_start();
    assert!(h.session.is_alive());
    assert!(h.session.home.is_trusted(h.session.cwd.as_ref().unwrap()));
    assert!(h.session.items.iter().all(|i| !matches!(i.kind, ItemKind::TrustRequest(_))));
}

/// The folder Claude keeps this session's transcripts in, made.
fn transcripts_of(h: &Harness) -> std::path::PathBuf {
    let project = std::fs::canonicalize(h.session.cwd.clone().unwrap()).unwrap();
    let slug: String = project.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let folder = h.session.home.projects_dir().join(slug);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

#[test]
fn what_is_said_before_the_history_shows_goes_after_it() {
    let mut h = harness_with("said", "turns", 0, false, Some("abc-124"));
    let folder = transcripts_of(&h);
    std::fs::write(folder.join("abc-124.jsonl"), r#"{"type":"user","message":{"role":"user","content":"fix the build"}}"#).unwrap();
    // A Space's agent, told of another version while it waits for trust.
    h.session.start(false);
    h.session.notice("two versions");
    h.session.trust_and_start();
    assert!(h.until(10., |s| s.items.iter().any(|i| matches!(&i.kind, ItemKind::User(t) if t == "fix the build"))), "its history shows");
    assert!(matches!(&h.session.items.last().unwrap().kind, ItemKind::Notice(t) if t == "two versions"));
}

#[test]
fn resuming_shows_the_transcript_and_resumes_it() {
    let mut h = harness_with("resume", "turns", 0, true, Some("abc-123"));
    let folder = transcripts_of(&h);
    std::fs::write(
        folder.join("abc-123.jsonl"),
        [
            r#"{"type":"user","message":{"role":"user","content":"fix the build"}}"#,
            r#"{"type":"assistant","uuid":"m1","message":{"role":"assistant","content":[{"type":"text","text":"Done."}],"usage":{"input_tokens":1000}}}"#,
        ]
        .join("\n"),
    )
    .unwrap();
    h.session.start(false);
    assert!(h.until(20., |s| !s.history_loading));
    assert_eq!(h.session.items.len(), 3);
    assert!(matches!(&h.session.items[2].kind, ItemKind::Notice(t) if t == "Resumed — 2 earlier messages"));
    assert_eq!(h.session.title.as_deref(), Some("fix the build"));
    assert_eq!(h.session.context_used, Some(1000));
    assert!(!h.session.is_alive(), "Claude starts with the first message");
    h.session.send("more", vec![]);
    assert!(h.until(20., |s| !s.in_turn()));
    assert_eq!(flag(&h.argv_wait(0), "--resume").as_deref(), Some("abc-123"));

    // Fork: the host is told where to branch.
    h.session.fork(Some("m1".into()), " a note ");
    let events = h.session.take_events();
    assert!(events.iter().any(|e| matches!(e, SessionEvent::Fork(p, n) if p.message_id.as_deref() == Some("m1") && n == "a note")), "{events:?}");
}

#[test]
fn handoff_hands_the_reply_to_the_host() {
    let mut h = harness("handoff", "turns", 0);
    h.session.start(true);
    h.session.handoff("ship it");
    assert!(matches!(&h.session.items.last().unwrap().kind, ItemKind::User(t) if t == "/handoff ship it"));
    assert!(h.until(20., |s| !s.in_turn()));
    let events = h.session.take_events();
    assert!(events.iter().any(|e| matches!(e, SessionEvent::Handoff(_))), "{events:?}");
    assert!(events.iter().any(|e| matches!(e, SessionEvent::TurnEnded { failure: None, .. })));
}
