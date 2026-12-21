//! The host against a fake `claude` (titan-core's fake_claude.py), with no
//! socket: what a client is sent, saving and coming back, and Titan GPUI's
//! sessions taken in.

use std::path::{Path, PathBuf};
use std::sync::Once;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use titan_core::ClaudeHome;
use titan_core::agentd::client::DaemonClient;
use titan_core::state::{SavedAgent, SavedRole, SavedSession, SavedState};
use titand::host::{Host, Options};

fn fake() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../titan-core/tests/fake_claude.py")
}

/// One Claude folder for every test: the environment is the process's.
fn claude_dir() -> PathBuf {
    static ONCE: Once = Once::new();
    let dir = std::env::temp_dir().join(format!("titand-claude-{}", std::process::id()));
    ONCE.call_once(|| {
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // SAFETY: set once, before any session starts.
        unsafe {
            std::env::set_var("CLAUDE_CONFIG_DIR", &dir);
            // None of the person's accounts: two of the tests' own, the
            // first every folder's but the `owned` projects.
            std::env::set_var("TITAN_GPUI_SCRIPT", "1");
            let owned: Vec<String> = OWNED.iter().map(|name| owned_dir(name).join("project").to_string_lossy().into_owned()).collect();
            let config = format!("claude-account = Main, {}\nclaude-account = Other, {}, {}\n", dir.display(), other_dir().display(), owned.join(", "));
            std::fs::write(dir.join("titan-config"), config).unwrap();
            std::env::set_var("TITAN_GPUI_CONFIG", dir.join("titan-config"));
            // Trusted there once, beside their worktrees, so titand has only
            // one test's to add to that file: two at once would lose one.
            let _ = std::fs::remove_dir_all(other_dir());
            for name in OWNED {
                let folder = owned_dir(name);
                ClaudeHome::at(other_dir()).trust(&if name == "reopened" { folder.join("project") } else { folder }).unwrap();
            }
            // Nothing written in the person's own support folder.
            std::env::set_var("TITAN_GPUI_SUPPORT_DIR", dir.join("support"));
        }
    });
    dir
}

/// The tests whose project the second account owns, by its real path.
const OWNED: [&str; 8] = ["made", "reopened", "restored", "blocked", "split", "idle", "busy", "right"];

fn owned_dir(name: &str) -> PathBuf {
    // Short: a socket's path is at most 104 bytes.
    std::fs::canonicalize("/tmp").unwrap().join(format!("titand-{name}-{}", std::process::id()))
}

/// The second account's Claude folder.
fn other_dir() -> PathBuf {
    std::env::temp_dir().join(format!("titand-claude-other-{}", std::process::id()))
}

/// One config file for every test: trusted one at a time.
static TRUST: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct T {
    dir: PathBuf,
    project: PathBuf,
}

impl Drop for T {
    /// The owned ones are in /tmp, which nothing else clears soon.
    fn drop(&mut self) {
        if self.dir.starts_with(std::fs::canonicalize("/tmp").unwrap()) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

impl T {
    fn new(name: &str) -> Self {
        let t = Self::at(std::env::temp_dir().join(format!("titand-{name}-{}", std::process::id())));
        trust(&claude_dir(), &t.project);
        t
    }

    /// One whose project is the second account's.
    fn owned(name: &str) -> Self {
        claude_dir();
        assert!(OWNED.contains(&name));
        Self::at(owned_dir(name))
    }

    fn at(dir: PathBuf) -> Self {
        let _ = std::fs::remove_dir_all(&dir);
        let project = dir.join("project");
        std::fs::create_dir_all(&project).unwrap();
        Self { dir, project }
    }

    fn opts(&self) -> Options {
        Options {
            state_file: self.dir.join("titand/state.json"),
            import_from: Some(self.dir.join("gpui-state.json")),
            claude: Some(fake()),
            env: vec![
                ("FAKE_LOG".into(), self.dir.join("log.jsonl").to_string_lossy().into()),
                ("FAKE_MODE".into(), "turns".into()),
                ("FAKE_DELAY".into(), "50".into()),
                // Run from inside an agent (Claude Code), the fake would pass
                // for an outside agent, and Titan's tools refuse those.
                ("CLAUDECODE".into(), "0".into()),
                ("AI_AGENT".into(), String::new()),
            ],
            daemon: None,
            tools: None,
            control: None,
            spaces_file: self.dir.join("titand/spaces.json"),
            browser: None,
            notify: None,
        }
    }
}

/// Titan's tools for the test's sessions: a socket whose calls the test
/// hands the host between ticks, as titand's main loop does.
type Call = (bool, Vec<u8>, titan_core::control::peer::SocketPeer, mpsc::Sender<Vec<u8>>);

struct Tools {
    rx: Receiver<Call>,
    _servers: Vec<titan_core::control::socket::LineServer>,
}

impl Tools {
    fn start(t: &T, opts: &mut Options) -> Tools {
        let helper = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/titan-mcp");
        assert!(helper.is_file(), "build titan-mcp first: cargo build -p titan-cli");
        let (tx, rx) = mpsc::channel::<Call>();
        let server = |control: bool, socket: &Path| {
            let tx = std::sync::Mutex::new(tx.clone());
            let answer: titan_core::control::socket::Answer = std::sync::Arc::new(move |line, peer| {
                let (reply, answered) = mpsc::channel();
                tx.lock().unwrap().send((control, line, peer, reply)).unwrap();
                answered.recv().unwrap()
            });
            titan_core::control::socket::LineServer::start(socket, answer).unwrap()
        };
        let (tools, control) = (t.dir.join("tools.sock"), t.dir.join("control.sock"));
        let servers = vec![server(false, &tools), server(true, &control)];
        opts.tools = Some((helper, tools));
        opts.control = Some(control);
        Tools { rx, _servers: servers }
    }

    fn serve(&self, host: &mut Host) {
        while let Ok((control, line, peer, reply)) = self.rx.try_recv() {
            if control {
                host.control_call(&line, &peer, reply);
            } else {
                let _ = reply.send(host.tool_call(&line, &peer).to_string().into_bytes());
            }
        }
    }
}

struct Client {
    rx: Receiver<String>,
    seen: Vec<Value>,
    /// Where `until` starts looking: lines before it are old news.
    start: usize,
}

fn client(host: &mut Host, id: u64) -> Client {
    let (tx, rx) = mpsc::channel();
    host.join(id, tx);
    Client { rx, seen: Vec::new(), start: 0 }
}

impl Client {
    fn drain(&mut self) {
        while let Ok(text) = self.rx.try_recv() {
            self.seen.extend(text.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()));
        }
    }

    /// From here on, `until` looks only at lines still to come.
    fn mark(&mut self) {
        self.drain();
        self.start = self.seen.len();
    }

    /// Ticks until a line matching `want` has arrived since `mark`, or
    /// panics after `secs`.
    fn until(&mut self, host: &mut Host, secs: f64, what: &str, want: impl Fn(&Value) -> bool) -> Value {
        self.until_with(host, None, secs, what, want)
    }

    fn until_with(&mut self, host: &mut Host, tools: Option<&Tools>, secs: f64, what: &str, want: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + Duration::from_secs_f64(secs);
        let mut from = self.start;
        loop {
            if let Some(tools) = tools {
                tools.serve(host);
            }
            host.tick();
            self.drain();
            if let Some(v) = self.seen[from..].iter().find(|v| want(v)) {
                return v.clone();
            }
            from = self.seen.len();
            assert!(Instant::now() < deadline, "no {what} in {:#?}", self.seen);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// What the fake's MCP call `label` was answered, once it has written it whole.
    fn answer(&mut self, host: &mut Host, tools: &Tools, dir: &Path, label: &str) -> Value {
        let file = dir.join(format!("{label}.json"));
        let read = || std::fs::read(&file).ok().and_then(|d| serde_json::from_slice::<Value>(&d).ok());
        self.until_with(host, Some(tools), 20., &format!("the answer to {label}"), |_| read().is_some());
        read().unwrap()
    }

    fn of(&self, kind: &str) -> Vec<&Value> {
        self.seen.iter().filter(|v| v["type"] == kind).collect()
    }
}

/// Ticks the host until `done`, or panics after `secs`.
fn tick_until(host: &mut Host, tools: &Tools, secs: f64, what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs_f64(secs);
    while !done() {
        assert!(Instant::now() < deadline, "no {what}");
        tools.serve(host);
        host.tick();
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn sessions(v: &Value) -> &Vec<Value> {
    v["sessions"].as_array().unwrap()
}

#[test]
fn a_turn_reaches_the_viewer_and_the_list() {
    let t = T::new("turn");
    let mut host = Host::new(t.opts());
    let mut c = client(&mut host, 1);
    c.drain();
    assert_eq!(c.seen[0]["type"], "hello");
    assert!(sessions(&c.seen[1]).is_empty());

    host.command(1, &json!({ "op": "new", "req": 7, "cwd": t.project, "title": "Cart" }));
    let created = c.until(&mut host, 5., "created", |v| v["type"] == "created");
    assert_eq!(created["req"], 7);
    let key = created["session"].as_str().unwrap().to_string();

    host.command(1, &json!({ "op": "open", "session": key }));
    c.until(&mut host, 5., "reset", |v| v["type"] == "reset" && v["session"] == key);
    host.command(1, &json!({ "op": "send", "session": key, "text": "hello there" }));
    let ended = c.until(&mut host, 15., "turn_ended", |v| v["event"] == "turn_ended");
    assert_eq!(ended["session"], key);
    assert_eq!(ended["title"], "Cart");
    let replies: Vec<_> = c.of("append").iter().flat_map(|v| v["items"].as_array().unwrap().clone()).filter(|i| i["kind"] == "assistant").collect();
    assert_eq!(replies[0]["text"], "reply to hello there");

    // The person's message came first, as its own item.
    let users: Vec<_> = c.of("append").iter().flat_map(|v| v["items"].as_array().unwrap().clone()).filter(|i| i["kind"] == "user").collect();
    assert_eq!(users[0]["text"], "hello there");
    // The list says it has news.
    let list = c.until(&mut host, 5., "unseen", |v| v["type"] == "sessions" && sessions(v).first().is_some_and(|s| s["unseen"] == true));
    assert_eq!(sessions(&list)[0]["title"], "Cart");
    c.mark();
    host.command(1, &json!({ "op": "seen", "session": key }));
    c.until(&mut host, 5., "seen", |v| v["type"] == "sessions" && sessions(v).first().is_some_and(|s| s["unseen"] == false));

    // A second viewer gets the whole feed at once.
    let mut d = client(&mut host, 2);
    host.command(2, &json!({ "op": "open", "session": key }));
    let reset = d.until(&mut host, 5., "reset", |v| v["type"] == "reset");
    assert!(reset["items"].as_array().unwrap().iter().any(|i| i["kind"] == "assistant"));

    // Unknown sessions are said so.
    host.command(1, &json!({ "op": "send", "req": 9, "session": "nope", "text": "x" }));
    let err = c.until(&mut host, 2., "error", |v| v["type"] == "error");
    assert_eq!(err["req"], 9);

    // quit is answered, and the host says it is to end.
    assert!(!host.quitting());
    host.command(1, &json!({ "op": "quit", "req": 10 }));
    c.until(&mut host, 2., "ok", |v| v["type"] == "ok" && v["req"] == 10);
    assert!(host.quitting());
}

#[test]
fn sessions_come_back_after_a_restart() {
    let t = T::new("restart");
    let key = {
        let mut host = Host::new(t.opts());
        let mut c = client(&mut host, 1);
        let key = host.create(t.project.clone(), Some("Search".into()), Some("first"));
        c.until(&mut host, 15., "turn_ended", |v| v["event"] == "turn_ended");
        host.shutdown();
        key
    };
    let saved: Value = serde_json::from_slice(&std::fs::read(t.dir.join("titand/state.json")).unwrap()).unwrap();
    let one = &saved["sessions"][0];
    assert_eq!(one["key"], key);
    assert_eq!(one["unseen"], true);
    assert!(one["conversation"].is_string(), "{saved:#}");

    let mut host = Host::new(t.opts());
    let mut c = client(&mut host, 1);
    c.drain();
    let list = sessions(&c.seen[1]);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["key"], key);
    assert_eq!(list[0]["title"], "Search");
    assert_eq!(list[0]["unseen"], true);
    // It carries on: a message starts its Claude again.
    host.command(1, &json!({ "op": "open", "session": key }));
    host.command(1, &json!({ "op": "send", "session": key, "text": "second" }));
    c.until(&mut host, 15., "turn_ended", |v| v["event"] == "turn_ended");
}

#[test]
fn titan_gpuis_conversations_are_taken_in_once() {
    let t = T::new("import");
    let agent = |key: &str, conversation: Option<&str>, role: Option<SavedRole>| {
        SavedSession::Agent(SavedAgent {
            key: key.into(),
            cwd: Some(t.project.to_string_lossy().into()),
            conversation: conversation.map(String::from),
            home_root: claude_dir().to_string_lossy().into(),
            permission_mode: "auto".into(),
            title: Some(format!("title {key}")),
            daemon_id: Some("1234".into()),
            role,
            ..Default::default()
        })
    };
    let gpui = SavedState {
        version: titan_core::state::VERSION,
        tabs: Vec::new(),
        current_tab: 0,
        sessions: vec![agent("a", Some("conv-a"), None), agent("w", Some("conv-w"), Some(SavedRole::Worker { parent: "a".into(), sandbox: None })), agent("never", None, None)],
        sidebar: Default::default(),
    };
    SavedState::write(&gpui.encode(), &t.dir.join("gpui-state.json")).unwrap();

    let mut host = Host::new(t.opts());
    let mut c = client(&mut host, 1);
    c.drain();
    let list = sessions(&c.seen[1]).clone();
    assert_eq!(list.iter().map(|s| s["key"].as_str().unwrap()).collect::<Vec<_>>(), ["a"]);
    let saved: Value = serde_json::from_slice(&std::fs::read(t.dir.join("titand/state.json")).unwrap()).unwrap();
    assert!(saved["sessions"][0].get("daemonID").is_none(), "Titan GPUI's process isn't attached: {saved:#}");
    assert_eq!(saved["sessions"][0]["conversation"], "conv-a");

    // Ended, it is gone, and the next start doesn't take it in again.
    host.command(1, &json!({ "op": "end", "session": "a" }));
    c.until(&mut host, 2., "empty list", |v| v["type"] == "sessions" && sessions(v).is_empty());
    drop(host);
    let mut host = Host::new(t.opts());
    let mut c = client(&mut host, 1);
    c.drain();
    assert!(sessions(&c.seen[1]).is_empty());
}

#[test]
fn a_worker_reports_to_the_session_that_started_it() {
    let t = T::new("worker");
    let mut opts = t.opts();
    let mcp = t.dir.join("mcp");
    std::fs::create_dir_all(&mcp).unwrap();
    opts.env.push(("FAKE_MCP_DIR".into(), mcp.to_string_lossy().into()));
    let tools = Tools::start(&t, &mut opts);
    let mut host = Host::new(opts);
    let mut c = client(&mut host, 1);
    let parent = host.create(t.project.clone(), Some("Lead".into()), None);
    host.command(1, &json!({ "op": "open", "session": parent }));

    // The parent's Claude calls worker_start through titan-mcp.
    let start = json!({ "task": "count the files", "name": "Counter" });
    host.command(1, &json!({ "op": "send", "session": parent, "text": format!("mcp start worker_start {start}") }));
    let list = c.until_with(&mut host, Some(&tools), 20., "the worker in the list", |v| v["type"] == "sessions" && sessions(v).iter().any(|s| s["parent"] == json!(parent)));
    let worker = sessions(&list).iter().find(|s| s["parent"] == json!(parent)).unwrap()["key"].as_str().unwrap().to_string();
    assert_eq!(sessions(&list).iter().find(|s| s["key"] == json!(worker)).unwrap()["title"], "Counter");
    let answered = c.answer(&mut host, &tools, &mcp, "start");
    let said = answered["result"]["content"][0]["text"].as_str().unwrap();
    assert!(said.starts_with(&format!("Started {worker}")), "{said}");

    // The worker finishes; the parent is told, as a message it takes in.
    c.until_with(&mut host, Some(&tools), 20., "the report in the parent's feed", |v| {
        v["session"] == json!(parent)
            && v["type"] == "append"
            && v["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|i| i["kind"] == "user" && i["text"].as_str().is_some_and(|t| t.starts_with("[Titan report] \"Counter\" finished") && t.contains("count the files")))
    });

    // worker_list, and a worker gets no workers of its own.
    // Queued: the parent may still be taking the report in.
    host.command(1, &json!({ "op": "queue", "session": parent, "text": "mcp list worker_list {}" }));
    let listed = c.answer(&mut host, &tools, &mcp, "list");
    let text = listed["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains(&worker) && text.contains("\"done\""), "{text}");
    host.command(1, &json!({ "op": "queue", "session": worker, "text": "mcp nested worker_start {\"task\":\"x\",\"name\":\"y\"}" }));
    let nested = c.answer(&mut host, &tools, &mcp, "nested");
    assert!(nested.get("error").is_some() || nested["result"]["isError"] == true, "{nested:#}");
    host.shutdown();

    // After a restart it is still that session's worker.
    let mut opts = t.opts();
    opts.tools = None;
    let mut host = Host::new(opts);
    let mut c = client(&mut host, 1);
    c.drain();
    let back = sessions(&c.seen[1]).iter().find(|s| s["key"] == json!(worker)).unwrap().clone();
    assert_eq!(back["parent"], json!(parent));
}

/// What titan_do answered: its Response, from the tool result's text.
fn response(answer: &Value) -> Value {
    serde_json::from_str(answer["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
}

#[test]
fn a_session_opens_reads_and_types_into_a_pane_in_rex() {
    let t = T::new("rex");
    let rex_log = t.dir.join("rex.log");
    // SAFETY: only this test's hosts ask Rex.
    unsafe {
        std::env::set_var("TITAND_REX", Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake/rex.py"));
        std::env::set_var("FAKE_REX_LOG", &rex_log);
    }
    let mut opts = t.opts();
    let mcp = t.dir.join("mcp");
    std::fs::create_dir_all(&mcp).unwrap();
    opts.env.push(("FAKE_MCP_DIR".into(), mcp.to_string_lossy().into()));
    let tools = Tools::start(&t, &mut opts);
    let control = opts.control.clone().unwrap();
    let mut host = Host::new(opts);
    let mut c = client(&mut host, 1);
    host.command(1, &json!({ "op": "here", "rex_block": "block:nvim" }));
    let key = host.create(t.project.clone(), Some("Dev".into()), None);
    let call = |label: &str, input: Value| format!("mcp {label} titan_do {input}");

    // Opening a pane to run a command asks the person first.
    c.mark();
    host.command(1, &json!({ "op": "send", "session": key, "text": call("split", json!({"action": "new_split", "arguments": {"direction": "down", "command": "npm test"}})) }));
    let ask = c.until_with(&mut host, Some(&tools), 20., "the question", |v| v["type"] == "ask");
    assert!(ask["text"].as_str().unwrap().contains("`npm test`"), "{ask}");
    host.command(1, &json!({ "op": "answer", "ask": ask["ask"], "answer": "once" }));
    let opened = response(&c.answer(&mut host, &tools, &mcp, "split"));
    assert_eq!(opened["ok"], true, "{opened}");
    let pane = opened["pane"].as_str().unwrap().to_string();
    let logged = std::fs::read_to_string(&rex_log).unwrap();
    // Other tests' hosts ask the fake Rex too (focus, from a click).
    let split: Vec<String> = logged.lines().map(|l| serde_json::from_str::<Vec<String>>(l).unwrap()).find(|a| a[0] == "split").unwrap();
    for word in ["--split", "below", "-b", "block:nvim", "-c", "/bin/sh", "npm test", "--keep-open"] {
        assert!(split.iter().any(|a| a.ends_with(word) || a == word), "{word} in {split:?}");
    }

    // Reading it asks nothing: what it shows, and how its command ended.
    host.command(1, &json!({ "op": "queue", "session": key, "text": call("read", json!({"action": "read_pane", "pane": pane})) }));
    let read = response(&c.answer(&mut host, &tools, &mcp, "read"));
    assert_eq!(read["text"], "$ echo hi\nhi", "{read}");
    assert_eq!(read["running"], false);
    assert_eq!(read["exitCode"], 0);

    // Typing asks; a no is a no.
    c.mark();
    host.command(1, &json!({ "op": "queue", "session": key, "text": call("no", json!({"action": "send_text", "pane": pane, "arguments": {"text": "ls\\n"}})) }));
    let ask = c.until_with(&mut host, Some(&tools), 20., "the typing question", |v| v["type"] == "ask");
    host.command(1, &json!({ "op": "answer", "ask": ask["ask"], "answer": "deny" }));
    let refused = response(&c.answer(&mut host, &tools, &mcp, "no"));
    assert_eq!(refused["ok"], false);
    assert!(refused["error"].as_str().unwrap().contains("said no"), "{refused}");

    // "In this pane": typed, and not asked again there.
    c.mark();
    host.command(1, &json!({ "op": "queue", "session": key, "text": call("yes", json!({"action": "send_text", "pane": pane, "arguments": {"text": "ls\\n"}})) }));
    let ask = c.until_with(&mut host, Some(&tools), 20., "the typing question again", |v| v["type"] == "ask");
    host.command(1, &json!({ "op": "answer", "ask": ask["ask"], "answer": "pane" }));
    assert_eq!(response(&c.answer(&mut host, &tools, &mcp, "yes"))["ok"], true);
    c.mark();
    host.command(1, &json!({ "op": "queue", "session": key, "text": call("again", json!({"action": "send_text", "pane": pane, "arguments": {"text": "pwd\\n"}})) }));
    assert_eq!(response(&c.answer(&mut host, &tools, &mcp, "again"))["ok"], true);
    assert!(c.seen[c.start..].iter().all(|v| v["type"] != "ask"), "asked again in a pane it may type in");
    let sent: Vec<Vec<String>> = std::fs::read_to_string(&rex_log).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).filter(|a: &Vec<String>| a[0] == "send").collect();
    assert_eq!(sent.iter().map(|a| a.last().unwrap().as_str()).collect::<Vec<_>>(), ["ls\n", "pwd\n"]);

    // Its panes, listed; another session can't use them.
    host.command(1, &json!({ "op": "queue", "session": key, "text": "mcp panes titan_panes {}" }));
    let panes = response(&c.answer(&mut host, &tools, &mcp, "panes"));
    let ids: Vec<&str> = panes["panes"].as_array().unwrap().iter().map(|p| p["id"].as_str().unwrap()).collect();
    assert_eq!(ids, [key.as_str(), pane.as_str()]);
    let other = host.create(t.project.clone(), Some("Other".into()), None);
    host.command(1, &json!({ "op": "send", "session": other, "text": call("theirs", json!({"action": "read_pane", "pane": pane})) }));
    let theirs = response(&c.answer(&mut host, &tools, &mcp, "theirs"));
    assert!(theirs["error"].as_str().unwrap().contains("another session"), "{theirs}");

    // Its shell commands' `titan do` and `titan panes` come to titand too.
    let started: Value = serde_json::from_str(std::fs::read_to_string(t.dir.join("log.jsonl")).unwrap().lines().next().unwrap()).unwrap();
    assert_eq!(started["titan"]["TITAN_SOCKET"], json!(control.to_string_lossy()), "{started}");
    assert_eq!(started["titan"]["TITAN_PANE"], json!(key));

    // Watching its pane: a line matching, and a command failing, are told.
    host.command(1, &json!({ "op": "open", "session": key }));
    host.command(1, &json!({ "op": "queue", "session": key, "text": format!("mcp watch worker_watch_pane {}", json!({"task": "fix it", "pane": pane, "pattern": "ERROR", "failures": true})) }));
    let watching = c.answer(&mut host, &tools, &mcp, "watch");
    assert!(watching["result"]["content"][0]["text"].as_str().unwrap().starts_with("Watching as "), "{watching}");
    let read_once = |host: &mut Host| {
        let reads = || std::fs::read_to_string(&rex_log).unwrap().lines().filter(|l| l.contains("\"capture\"")).count();
        let before = reads();
        tick_until(host, &tools, 10., "a read of the pane", || reads() > before);
    };
    // Out of its turn, past the moments right after it, and read once
    // (that only takes note).
    let quiet = Instant::now() + Duration::from_millis(3500);
    tick_until(&mut host, &tools, 10., "a quiet moment", || Instant::now() > quiet);
    read_once(&mut host);
    // The new output and how the command ended, both at once: a watcher
    // reading between two writes would see the error without the exit.
    let next = format!("{}.pane.next", rex_log.display());
    std::fs::write(&next, json!({ "shown": "$ echo hi\nhi\n$ npm test\nERROR: cart is empty\nok then\n", "exit": 1 }).to_string()).unwrap();
    std::fs::rename(&next, format!("{}.pane", rex_log.display())).unwrap();
    c.mark();
    let told = c.until_with(&mut host, Some(&tools), 20., "the pane's output in the feed", |v| {
        v["session"] == json!(key) && v["type"] == "append" && v["items"].as_array().unwrap().iter().any(|i| i["kind"] == "user" && i["text"].as_str().is_some_and(|t| t.contains("Pane output")))
    });
    let text = told["items"].as_array().unwrap().iter().find_map(|i| i["text"].as_str().filter(|t| t.contains("Pane output"))).unwrap().to_string();
    assert!(text.contains("ERROR: cart is empty") && text.contains("exited with 1") && text.contains("fix it"), "{text}");
    assert!(!text.contains("ok then") && !text.contains("echo hi"), "only what matched, and only what's new: {text}");
}

fn git(dir: &Path, args: &[&str]) {
    let ok = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .output()
        .unwrap();
    assert!(ok.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&ok.stderr));
}

#[test]
fn a_space_works_in_a_worktree_of_its_own() {
    let t = T::new("plain-space");
    git(&t.project, &["init", "-q", "-b", "main"]);
    std::fs::write(t.project.join("README.md"), "hi\n").unwrap();
    git(&t.project, &["add", "."]);
    git(&t.project, &["commit", "-q", "-m", "start"]);
    let mut host = Host::new(t.opts());
    let mut c = client(&mut host, 1);
    c.drain();
    host.command(1, &json!({ "op": "new_space", "req": 3, "name": "Dark mode", "goal": "add a dark theme", "folder": t.project }));
    let made = c.until(&mut host, 10., "the Space made", |v| v["type"] == "created" || v["type"] == "error");
    assert_eq!(made["type"], "created", "{made}");
    let (space, agent) = (made["space"].as_str().unwrap().to_string(), made["session"].as_str().unwrap().to_string());
    let tree = t.dir.join("project.worktrees/space-dark-mode");
    assert!(tree.join("README.md").is_file(), "no worktree at {}", tree.display());
    host.command(1, &json!({ "op": "open", "session": agent }));
    c.until(&mut host, 15., "its reply to the brief", |v| v["session"] == json!(agent) && v.to_string().contains("reply to [Titan Space]"));
    let log = std::fs::read_to_string(t.dir.join("log.jsonl")).unwrap();
    assert!(!log.contains("--plugin-dir"), "a plain Space's session is a plain session");

    // Work in its checkout: a commit on its branch, and a file not committed.
    std::fs::write(tree.join("theme.css"), "dark\n").unwrap();
    git(&tree, &["add", "theme.css"]);
    git(&tree, &["commit", "-q", "-m", "A dark theme"]);
    std::fs::write(tree.join("notes.txt"), "x\n").unwrap();
    host.command(1, &json!({ "op": "board", "req": 4, "space": space }));
    let board = c.until(&mut host, 10., "the board", |v| v["type"] == "board" || v["type"] == "error");
    let parts: Vec<(String, String)> =
        board["sections"].as_array().unwrap().iter().map(|s| (s["title"].as_str().unwrap().to_string(), s["text"].as_str().unwrap().to_string())).collect();
    let titles: Vec<&str> = parts.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(titles, ["Goal", "Committed on space/dark-mode", "Not committed yet", "Changed since it started"], "{board}");
    assert_eq!(parts[0].1, "add a dark theme");
    assert!(parts[1].1.contains("A dark theme") && parts[2].1.contains("?? notes.txt") && parts[3].1.contains("theme.css"), "{board}");

    // The session moves the worktree to a branch of its own and merges
    // work from main: the board names that branch, and the merge is one line.
    git(&tree, &["checkout", "-q", "-b", "feature/dark"]);
    git(&t.project, &["checkout", "-q", "main"]);
    for n in 0..3 {
        std::fs::write(t.project.join(format!("other{n}.txt")), "x\n").unwrap();
        git(&t.project, &["add", "."]);
        git(&t.project, &["commit", "-q", "-m", &format!("Someone else's {n}")]);
    }
    git(&tree, &["merge", "-q", "--no-edit", "main"]);
    host.command(1, &json!({ "op": "board", "req": 5, "space": space }));
    let board = c.until(&mut host, 10., "the board again", |v| v["type"] == "board" && v["req"] == 5);
    assert_eq!(board["branch"], "feature/dark");
    let committed = &board["sections"][1];
    assert_eq!(committed["title"], "Committed on feature/dark", "{board}");
    let text = committed["text"].as_str().unwrap();
    assert!(text.contains("Merge branch 'main'") && !text.contains("Someone else's"), "only the branch's own commits: {text}");

    // Its session ended, opening the Space starts another there.
    host.command(1, &json!({ "op": "end", "session": agent }));
    host.command(1, &json!({ "op": "open_space", "space": space }));
    let again = c.until(&mut host, 10., "the session again", |v| v["type"] == "created" && v["session"] != json!(agent));
    assert_eq!(again["cwd"].as_str().map(|p| std::fs::canonicalize(p).unwrap()), Some(std::fs::canonicalize(&tree).unwrap()));
    let again = again["session"].as_str().unwrap().to_string();

    // Deleted with its worktree: no longer listed, its checkout and session
    // gone, its branch kept with its commits.
    c.mark();
    host.command(1, &json!({ "op": "delete_space", "req": 6, "space": space, "worktree": true }));
    let deleted = c.until(&mut host, 10., "the Space deleted", |v| v["req"] == 6);
    assert_eq!(deleted["type"], "deleted", "{deleted}");
    c.until(&mut host, 5., "the Spaces without it", |v| v["type"] == "spaces" && v["spaces"].as_array().unwrap().is_empty());
    assert!(!tree.exists(), "the worktree is still at {}", tree.display());
    let list = c.until(&mut host, 5., "the sessions without its agent", |v| v["type"] == "sessions");
    assert!(!sessions(&list).iter().any(|s| s["key"] == json!(again)), "{list}");
    let branches = std::process::Command::new("git").args(["branch", "--list", "space/dark-mode"]).current_dir(&t.project).output().unwrap();
    assert!(String::from_utf8_lossy(&branches.stdout).contains("space/dark-mode"), "its branch went too");
    host.command(1, &json!({ "op": "delete_space", "req": 7, "space": space }));
    let twice = c.until(&mut host, 5., "deleting it again", |v| v["req"] == 7);
    assert_eq!(twice["type"], "error");
}

/// A Space of `t`'s project whose session was started before titand went by
/// the project: under the first account, whose folder has the conversation.
struct OldSpace {
    tree: PathBuf,
    key: String,
    conversation: String,
}

impl OldSpace {
    fn new(t: &T, name: &str, opts: Options) -> Self {
        commit_project(t);
        let tree = t.dir.join("project.worktrees/space-old");
        git(&t.project, &["worktree", "add", "-q", "-b", "space/old", &tree.to_string_lossy()]);
        let conversation = format!("conv-{name}-{}", std::process::id());
        let mut opts = opts;
        opts.env.extend([("FAKE_SESSION".into(), conversation.clone()), ("FAKE_TRANSCRIPT".into(), "1".into())]);
        trust(&claude_dir(), &tree);
        let mut host = Host::new(opts);
        let mut c = client(&mut host, 1);
        // A plain session in the worktree goes by that folder: the first account.
        let key = host.create(tree.clone(), Some("Space: Old".into()), Some("remember this"));
        c.until(&mut host, 15., "turn_ended", |v| v["event"] == "turn_ended");
        host.shutdown();
        let space = json!({ "id": "old", "name": "Old", "goal": "g", "project": t.project, "agent": key, "conversation": conversation, "direct": true,
            "worktree": { "path": tree, "branch": "space/old", "repository": t.project, "base": "HEAD", "madeBranch": true } });
        let old = Self { tree, key, conversation };
        std::fs::write(t.dir.join("titand/spaces.json"), json!({ "spaces": [space] }).to_string()).unwrap();
        assert_eq!(starts(t)[0].0, claude_dir().to_string_lossy());
        // What Claude Code keeps beside a transcript.
        let beside = old.transcript(&claude_dir()).with_extension("").join("subagents");
        std::fs::create_dir_all(&beside).unwrap();
        std::fs::write(beside.join("agent-1.jsonl"), "{}\n").unwrap();
        old
    }

    fn transcript(&self, home: &Path) -> PathBuf {
        let slug: String = self.tree.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' }).collect();
        home.join("projects").join(slug).join(format!("{}.jsonl", self.conversation))
    }

    /// Its whole conversation is in the second account's folder, and still in the first's.
    fn is_carried(&self) {
        let (from, to) = (self.transcript(&claude_dir()), self.transcript(&other_dir()));
        let (was, now) = (std::fs::read_to_string(&from).expect("the first account's copy is gone"), std::fs::read_to_string(&to).expect("not copied"));
        assert!(was.contains("remember this") && now.starts_with(&was), "{now}");
        assert!(to.with_extension("").join("subagents/agent-1.jsonl").is_file(), "without its subagents");
    }
}

fn trust(home: &Path, folder: &Path) {
    let _held = TRUST.lock().unwrap_or_else(|e| e.into_inner());
    ClaudeHome::at(home).trust(folder).unwrap();
}

fn commit_project(t: &T) {
    git(&t.project, &["init", "-q", "-b", "main"]);
    git(&t.project, &["commit", "-q", "--allow-empty", "-m", "start"]);
}

/// Each Claude started in `t`: its Claude folder, and the conversation it resumed.
fn starts(t: &T) -> Vec<(String, Option<String>)> {
    let log = std::fs::read_to_string(t.dir.join("log.jsonl")).unwrap_or_default();
    log.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok().filter(|v| v["argv"].is_array()))
        .map(|v| {
            let argv: Vec<&str> = v["argv"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
            (v["config"].as_str().unwrap_or_default().to_string(), argv.iter().position(|a| *a == "--resume").map(|i| argv[i + 1].to_string()))
        })
        .collect()
}

/// `key` says `text` and is answered.
fn say(host: &mut Host, c: &mut Client, key: &str, text: &str) {
    c.mark();
    host.command(1, &json!({ "op": "open", "session": key }));
    host.command(1, &json!({ "op": "send", "session": key, "text": text }));
    c.until(host, 15., &format!("the answer to {text}"), |v| v["event"] == "turn_ended" && v["session"] == json!(key));
}

/// titan-agentd, in this process, and a connection to it.
fn agentd(t: &T) -> std::sync::Arc<DaemonClient> {
    let socket = t.dir.join("d.sock");
    let at = socket.clone();
    std::thread::spawn(move || titan_core::agentd::server::run_with(&at, Duration::from_secs(600)));
    let deadline = Instant::now() + Duration::from_secs(5);
    while std::os::unix::net::UnixStream::connect(&socket).is_err() {
        assert!(Instant::now() < deadline, "no daemon at {}", socket.display());
        std::thread::sleep(Duration::from_millis(20));
    }
    connect(t)
}

fn connect(t: &T) -> std::sync::Arc<DaemonClient> {
    std::sync::Arc::new(DaemonClient::new(t.dir.join("d.sock"), None))
}

fn running(daemon: &std::sync::Arc<DaemonClient>) -> Vec<i32> {
    daemon.list().iter().filter(|s| s.running).filter_map(|s| s.pid).collect()
}

#[test]
fn a_new_space_runs_as_its_projects_account() {
    let t = T::owned("made");
    commit_project(&t);
    let mut host = Host::new(t.opts());
    let mut c = client(&mut host, 1);
    host.command(1, &json!({ "op": "new_space", "req": 1, "name": "Mine", "goal": "g", "folder": t.project }));
    let made = c.until(&mut host, 10., "the Space made", |v| v["type"] == "created" || v["type"] == "error");
    assert_eq!(made["type"], "created", "{made}");
    c.until(&mut host, 15., "its answer to the brief", |v| v["event"] == "turn_ended");
    // Its worktree is beside the project, in no account's folder.
    assert!(!Path::new(made["cwd"].as_str().unwrap()).starts_with(&t.project));
    assert_eq!(starts(&t), [(other_dir().to_string_lossy().into_owned(), None)]);
}

#[test]
fn a_space_reopened_takes_its_conversation_to_its_projects_account() {
    let t = T::owned("reopened");
    let old = OldSpace::new(&t, "reopened", t.opts());
    // Its session was ended, so the Space is opened again.
    std::fs::remove_file(t.dir.join("titand/state.json")).unwrap();
    let mut host = Host::new(t.opts());
    let mut c = client(&mut host, 1);
    host.command(1, &json!({ "op": "open_space", "space": "old" }));
    let key = c.until(&mut host, 10., "the session", |v| v["type"] == "created")["session"].as_str().unwrap().to_string();
    say(&mut host, &mut c, &key, "go on");
    assert_eq!(starts(&t)[1..], [(other_dir().to_string_lossy().into_owned(), Some(old.conversation.clone()))]);
    assert!(c.seen.iter().any(|v| v.to_string().contains("remember this")), "its history shows");
    old.is_carried();
}

#[test]
fn a_saved_space_session_moves_to_its_projects_account() {
    let t = T::owned("restored");
    let old = OldSpace::new(&t, "restored", t.opts());
    let mut host = Host::new(t.opts());
    let mut c = client(&mut host, 1);
    say(&mut host, &mut c, &old.key, "go on");
    assert_eq!(starts(&t)[1..], [(other_dir().to_string_lossy().into_owned(), Some(old.conversation.clone()))]);
    assert!(c.seen.iter().any(|v| v.to_string().contains("remember this")), "its history shows");
    old.is_carried();
    host.shutdown();
    let saved: Value = serde_json::from_slice(&std::fs::read(t.dir.join("titand/state.json")).unwrap()).unwrap();
    assert_eq!(saved["sessions"][0]["homeRoot"], json!(other_dir()), "{saved:#}");
}

#[test]
fn a_space_whose_conversation_cant_be_copied_says_so() {
    let t = T::owned("blocked");
    let old = OldSpace::new(&t, "blocked", t.opts());
    let folder = old.transcript(&other_dir()).parent().unwrap().to_path_buf();
    std::fs::create_dir_all(folder.parent().unwrap()).unwrap();
    std::fs::write(&folder, "in the way").unwrap();
    // Saved: it stays where its conversation is, and its feed says why.
    let mut host = Host::new(t.opts());
    let mut c = client(&mut host, 1);
    host.command(1, &json!({ "op": "open", "session": old.key }));
    c.until(&mut host, 5., "why, in its feed", |v| v.to_string().contains("conversation couldn't be copied"));
    say(&mut host, &mut c, &old.key, "go on");
    assert_eq!(starts(&t)[1..], [(claude_dir().to_string_lossy().into_owned(), Some(old.conversation.clone()))]);
    // Ended and opened again: an error, not a new conversation.
    host.command(1, &json!({ "op": "end", "session": old.key }));
    c.mark();
    host.command(1, &json!({ "op": "open_space", "req": 2, "space": "old" }));
    let said = c.until(&mut host, 5., "the error", |v| v["type"] == "created" || v["type"] == "error");
    assert!(said["type"] == "error" && said["error"].as_str().unwrap().contains("Couldn't copy"), "{said}");
    assert_eq!(starts(&t).len(), 2);
}

#[test]
fn a_space_with_two_versions_of_its_conversation_says_so() {
    let t = T::owned("split");
    let old = OldSpace::new(&t, "split", t.opts());
    let (from, to) = (old.transcript(&claude_dir()), old.transcript(&other_dir()));
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    let theirs = r#"{"type":"user","uuid":"o1","message":{"role":"user","content":"said as the other"}}"#.to_string() + "\n";
    std::fs::write(&to, &theirs).unwrap();
    let before = std::fs::read(&from).unwrap();
    let says = |v: &Value| v.to_string().contains("two versions") && v.to_string().contains(&*from.to_string_lossy());
    // Saved, then ended and opened again.
    let mut host = Host::new(t.opts());
    let mut c = client(&mut host, 1);
    host.command(1, &json!({ "op": "open", "session": old.key }));
    c.until(&mut host, 5., "the two versions, in its feed", says);
    say(&mut host, &mut c, &old.key, "go on");
    host.command(1, &json!({ "op": "end", "session": old.key }));
    c.mark();
    host.command(1, &json!({ "op": "open_space", "space": "old" }));
    let key = c.until(&mut host, 5., "the session", |v| v["type"] == "created")["session"].as_str().unwrap().to_string();
    host.command(1, &json!({ "op": "open", "session": key }));
    c.until(&mut host, 5., "the two versions again", says);
    assert_eq!(starts(&t)[1..], [(other_dir().to_string_lossy().into_owned(), Some(old.conversation.clone()))]);
    assert_eq!(std::fs::read(&from).unwrap(), before, "the first account's is as it was");
    assert!(std::fs::read_to_string(&to).unwrap().starts_with(&theirs), "and so is the other's, gone on from");
}

#[test]
fn an_idle_space_kept_by_agentd_is_ended_and_moves() {
    let t = T::owned("idle");
    let daemon = agentd(&t);
    let with = |daemon: &std::sync::Arc<DaemonClient>| Options { daemon: Some(daemon.clone()), ..t.opts() };
    let old = OldSpace::new(&t, "idle", with(&daemon));
    daemon.disconnect();
    let watch = connect(&t);
    let before = running(&watch);
    assert_eq!(before.len(), 1, "titan-agentd kept it");

    let daemon = connect(&t);
    let mut host = Host::new(with(&daemon));
    assert!(running(&watch).is_empty(), "the old account's process is gone before the new one's starts");
    let mut c = client(&mut host, 1);
    say(&mut host, &mut c, &old.key, "go on");
    assert_eq!(starts(&t)[1..], [(other_dir().to_string_lossy().into_owned(), Some(old.conversation.clone()))]);
    old.is_carried();
    let after = running(&watch);
    assert!(after.len() == 1 && after != before, "{before:?} then {after:?}");

    // On the right account now, it stays: the next titand attaches to it.
    host.shutdown();
    daemon.disconnect();
    let mut host = Host::new(with(&connect(&t)));
    let mut c = client(&mut host, 1);
    say(&mut host, &mut c, &old.key, "and again");
    assert_eq!((running(&watch), starts(&t).len()), (after, 2));
    host.command(1, &json!({ "op": "end", "session": old.key }));
}

#[test]
fn a_space_in_a_turn_finishes_it_before_it_moves() {
    let t = T::owned("busy");
    let daemon = agentd(&t);
    let with = |daemon: &std::sync::Arc<DaemonClient>| {
        let mut opts = Options { daemon: Some(daemon.clone()), ..t.opts() };
        opts.env.retain(|(k, _)| k != "FAKE_DELAY");
        opts.env.push(("FAKE_DELAY".into(), "2000".into()));
        opts
    };
    let old = OldSpace::new(&t, "busy", with(&daemon));
    daemon.disconnect();
    // A turn is running when titand goes.
    let daemon = connect(&t);
    let before = running(&daemon);
    let id = daemon.list()[0].id;
    let line = json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "text", "text": "long work" }] } });
    daemon.send(titan_core::agentd::wire::Message::Input { id, data: format!("{line}\n").into_bytes() });
    while !daemon.list()[0].working {
        std::thread::sleep(Duration::from_millis(10));
    }

    let mut host = Host::new(with(&daemon));
    let mut c = client(&mut host, 1);
    host.command(1, &json!({ "op": "open", "session": old.key }));
    c.until(&mut host, 15., "the turn's reply", |v| v.to_string().contains("reply to long work"));
    assert_eq!((running(&daemon), starts(&t).len()), (before, 1), "the turn went on in its own process");
    c.until(&mut host, 15., "its end", |v| v["event"] == "turn_ended");
    host.shutdown();
    daemon.disconnect();

    // Idle at the next start: it moves, with that turn too.
    let daemon = connect(&t);
    let mut host = Host::new(with(&daemon));
    let mut c = client(&mut host, 1);
    say(&mut host, &mut c, &old.key, "go on");
    assert_eq!(starts(&t)[1..], [(other_dir().to_string_lossy().into_owned(), Some(old.conversation.clone()))]);
    assert!(std::fs::read_to_string(old.transcript(&other_dir())).unwrap().contains("reply to long work"));
    host.command(1, &json!({ "op": "end", "session": old.key }));
}

#[test]
fn a_space_on_the_right_account_stays_as_it_is() {
    let t = T::owned("right");
    let old = OldSpace::new(&t, "right", t.opts());
    // As one made while its account was right: saved there, its conversation only there.
    let (from, to) = (old.transcript(&claude_dir()), old.transcript(&other_dir()));
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    std::fs::rename(&from, &to).unwrap();
    let file = t.dir.join("titand/state.json");
    let mut saved: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    saved["sessions"][0]["homeRoot"] = json!(other_dir());
    saved["sessions"][0]["configDirOverride"] = json!(other_dir());
    std::fs::write(&file, saved.to_string()).unwrap();
    let mut host = Host::new(t.opts());
    let mut c = client(&mut host, 1);
    say(&mut host, &mut c, &old.key, "go on");
    assert_eq!(starts(&t)[1..], [(other_dir().to_string_lossy().into_owned(), Some(old.conversation.clone()))]);
    assert!(!from.exists(), "nothing written in the other account's folder");
}


#[test]
fn a_session_browses_in_a_chrome_of_its_own() {
    let t = T::new("browser");
    let mut opts = t.opts();
    let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake/browser.py");
    opts.browser = Some(titand::browser::Browser { command: fake.clone(), args: vec!["--isolated".into(), "--idleTimeout".into(), "30m".into()] });
    opts.env.push(("FAKE_BROWSER_LOG".into(), t.dir.join("browser.log").to_string_lossy().into()));
    opts.env.push(("FAKE_MCP_DIR".into(), t.dir.to_string_lossy().into()));
    let mut host = Host::new(opts);
    let mut c = client(&mut host, 1);
    host.command(1, &json!({ "op": "new", "req": 1, "cwd": t.project, "title": "Web" }));
    let key = c.until(&mut host, 5., "created", |v| v["type"] == "created")["session"].as_str().unwrap().to_string();

    // It opens a page through Chrome DevTools MCP.
    host.command(1, &json!({ "op": "send", "session": key, "text": "mcp nav chrome-devtools/new_page {\"url\": \"http://localhost:3000\"}" }));
    c.until(&mut host, 15., "turn_ended", |v| v["event"] == "turn_ended" && v["session"] == json!(key));
    let answer = std::fs::read_to_string(t.dir.join("nav.json")).unwrap();
    assert!(answer.contains("1: http://localhost:3000 [selected]"), "{answer}");
    let called = std::fs::read_to_string(t.dir.join("browser.log")).unwrap();
    assert!(called.contains("\"--isolated\"") && called.contains("\"name\": \"new_page\""), "{called}");

    // Claude was started with it beside its other servers, told of it, and may read pages without asking.
    let started: Value = serde_json::from_str(std::fs::read_to_string(t.dir.join("log.jsonl")).unwrap().lines().next().unwrap()).unwrap();
    let argv: Vec<String> = serde_json::from_value(started["argv"].clone()).unwrap();
    let after = |flag: &str| argv[argv.iter().position(|a| a == flag).unwrap_or_else(|| panic!("no {flag}: {argv:?}")) + 1].clone();
    let config: Value = serde_json::from_str(&after("--mcp-config")).unwrap();
    assert_eq!(config["mcpServers"]["chrome-devtools"]["command"], json!(fake.to_string_lossy()));
    assert_eq!(config["mcpServers"]["chrome-devtools"]["args"], json!(["--isolated", "--idleTimeout", "30m"]));
    assert!(after("--allowedTools").contains("mcp__chrome-devtools__take_snapshot"));
    assert!(!after("--allowedTools").contains("mcp__chrome-devtools__click"), "acting on a page asks");
    assert!(argv.iter().any(|a| a.contains("chrome-devtools MCP server's tools")), "the prompt tells of it");
}

#[test]
fn an_accounts_own_chrome_devtools_is_seen() {
    let t = T::new("ownbrowser");
    let home = ClaudeHome::at(t.dir.join("account"));
    std::fs::create_dir_all(t.dir.join("account")).unwrap();
    assert!(!titand::browser::account_has_it(&home), "no config");
    std::fs::write(home.config_file(), r#"{"mcpServers": {"notas": {"command": "notas-mcp"}}}"#).unwrap();
    assert!(!titand::browser::account_has_it(&home), "another server");
    std::fs::write(home.config_file(), r#"{"mcpServers": {"chrome-devtools": {"command": "npx", "args": ["-y", "chrome-devtools-mcp@1.12.0"]}}}"#).unwrap();
    assert!(titand::browser::account_has_it(&home), "its own");
}

#[test]
fn without_a_browser_a_session_is_told_so() {
    let t = T::new("nobrowser");
    let mut host = Host::new(t.opts());
    let mut c = client(&mut host, 1);
    host.command(1, &json!({ "op": "new", "req": 1, "cwd": t.project, "title": "Web" }));
    let key = c.until(&mut host, 5., "created", |v| v["type"] == "created")["session"].as_str().unwrap().to_string();
    host.command(1, &json!({ "op": "send", "session": key, "text": "hi" }));
    c.until(&mut host, 15., "turn_ended", |v| v["event"] == "turn_ended");
    let started = std::fs::read_to_string(t.dir.join("log.jsonl")).unwrap();
    assert!(started.contains("There is no browser in this Titan") && !started.contains("mcp__chrome-devtools"), "{started}");
}

/// A stand-in for terminal-notifier that writes its arguments, a line each call.
fn fake_notifier(t: &T) -> (PathBuf, PathBuf) {
    let (script, log) = (t.dir.join("notifier.sh"), t.dir.join("notified.log"));
    std::fs::write(&script, format!("#!/bin/sh\nprintf '%s|' \"$@\" >> '{}'\necho >> '{}'\n", log.display(), log.display())).unwrap();
    std::process::Command::new("chmod").arg("+x").arg(&script).status().unwrap();
    (script, log)
}

fn notified(log: &Path, until: impl Fn(&str) -> bool) -> String {
    let start = Instant::now();
    loop {
        let text = std::fs::read_to_string(log).unwrap_or_default();
        if until(&text) || start.elapsed() > Duration::from_secs(5) {
            return text;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_notification_goes_out_while_no_neovim_has_the_focus_and_a_click_opens_the_session() {
    let t = T::new("notify");
    let (script, log) = fake_notifier(&t);
    let mut opts = t.opts();
    opts.notify = Some((titand::notify::Notifier::Clickable(script), t.dir.join("titand.sock")));
    let mut host = Host::new(opts);
    let mut c = client(&mut host, 1);
    host.command(1, &json!({ "op": "new", "req": 1, "cwd": t.project, "title": "Cart" }));
    let key = c.until(&mut host, 5., "created", |v| v["type"] == "created")["session"].as_str().unwrap().to_string();

    // Neovim has the focus: the turn's end is told in Neovim only.
    host.command(1, &json!({ "op": "focus", "focused": true, "rex_block": "block:nvim" }));
    host.command(1, &json!({ "op": "send", "session": key, "text": "first" }));
    c.until(&mut host, 15., "turn_ended", |v| v["event"] == "turn_ended");
    std::thread::sleep(Duration::from_millis(300));
    assert!(std::fs::read_to_string(&log).unwrap_or_default().is_empty(), "posted while Neovim had the focus");

    // It lost the focus: the next one is posted, as this session's.
    host.command(1, &json!({ "op": "focus", "focused": false }));
    c.mark();
    host.command(1, &json!({ "op": "send", "session": key, "text": "second" }));
    c.until(&mut host, 15., "turn_ended", |v| v["event"] == "turn_ended");
    let posted = notified(&log, |t| t.contains("-message"));
    assert!(posted.contains(&format!("-group|titand-{key}|")) && posted.contains("|-subtitle|Cart|") && posted.contains("|-message|Finished ("), "{posted}");
    assert!(posted.contains("|-activate|com.superlogical.rex|"), "{posted}");
    assert!(posted.contains(&format!(" show '{key}'|")), "a click runs titand show: {posted}");

    // The click: the session opens in the Neovim used last.
    c.mark();
    host.command(1, &json!({ "op": "show", "session": key }));
    let shown = c.until(&mut host, 2., "show", |v| v["type"] == "show");
    assert_eq!(shown["session"], json!(key));

    // Looked at: its notification is taken away.
    host.command(1, &json!({ "op": "seen", "session": key }));
    let removed = notified(&log, |t| t.contains("-remove"));
    assert!(removed.contains(&format!("-remove|titand-{key}|")), "{removed}");
}

#[test]
fn the_inbox_has_what_waits_on_the_person_and_answers_it() {
    let t = T::new("inbox");
    let mut opts = t.opts();
    for (k, v) in &mut opts.env {
        if k == "FAKE_MODE" {
            *v = "yolo".into();
        }
    }
    let mut host = Host::new(opts);
    let mut c = client(&mut host, 1);
    host.command(1, &json!({ "op": "new", "req": 1, "cwd": t.project, "title": "Deploy" }));
    let key = c.until(&mut host, 5., "created", |v| v["type"] == "created")["session"].as_str().unwrap().to_string();
    host.command(1, &json!({ "op": "send", "session": key, "text": "look around" }));
    c.until(&mut host, 15., "waiting", |v| v["event"] == "waiting");

    // Claude waits on a permission: first in the inbox, answerable there.
    host.command(1, &json!({ "op": "inbox", "req": 5 }));
    let inbox = c.until(&mut host, 2., "the inbox", |v| v["type"] == "inbox" && v["req"] == 5);
    let first = &inbox["items"][0];
    assert_eq!((first["word"].as_str(), first["title"].as_str(), first["needs_answer"].as_bool()), (Some("permission"), Some("Deploy"), Some(true)), "{inbox}");
    let request = first["request_id"].as_str().unwrap().to_string();
    host.command(1, &json!({ "op": "allow", "session": key, "request_id": request }));
    c.until(&mut host, 15., "turn_ended", |v| v["event"] == "turn_ended");

    // It finished: in the inbox until looked at.
    c.mark();
    host.command(1, &json!({ "op": "inbox", "req": 6 }));
    let inbox = c.until(&mut host, 2., "the inbox", |v| v["type"] == "inbox" && v["req"] == 6);
    let words: Vec<&str> = inbox["items"].as_array().unwrap().iter().filter_map(|i| i["word"].as_str()).collect();
    assert_eq!(words, ["finished"], "{inbox}");
    host.command(1, &json!({ "op": "seen", "session": key }));
    c.mark();
    host.command(1, &json!({ "op": "inbox", "req": 7 }));
    let inbox = c.until(&mut host, 2., "the inbox", |v| v["type"] == "inbox" && v["req"] == 7);
    assert!(inbox["items"].as_array().unwrap().is_empty(), "{inbox}");
}

#[test]
fn a_question_reaches_the_viewer_whole_and_takes_every_answer() {
    let t = T::new("question");
    let mut host = Host::new(t.opts());
    let mut c = client(&mut host, 1);
    host.command(1, &json!({ "op": "new", "req": 1, "cwd": t.project, "title": "Plan" }));
    let key = c.until(&mut host, 5., "created", |v| v["type"] == "created")["session"].as_str().unwrap().to_string();
    host.command(1, &json!({ "op": "open", "session": key }));
    c.until(&mut host, 5., "reset", |v| v["type"] == "reset" && v["session"] == key);

    // Two questions, the second with several picks: not for the inbox's 1-9.
    let asked = json!({ "questions": [
        { "question": "Which database?", "header": "Storage", "multiSelect": false, "options": [
            { "label": "Postgres", "description": "What the others use" }, { "label": "SQLite", "description": "One file" }] },
        { "question": "Which checks?", "header": "Checks", "multiSelect": true, "options": [
            { "label": "Unit", "description": "" }, { "label": "End to end", "description": "" }] },
    ] });
    host.command(1, &json!({ "op": "send", "session": key, "text": format!("ask {asked}") }));
    let pending = |v: &Value| v["items"].as_array().is_some_and(|items| items.iter().any(|i| i["kind"] == "permission" && i["status"] == "pending"));
    let shown = c.until(&mut host, 15., "the question in the feed", |v| (v["type"] == "append" || v["type"] == "update") && pending(v));
    let item = shown["items"].as_array().unwrap().iter().find(|i| i["kind"] == "permission").unwrap().clone();
    let questions = item["questions"].as_array().unwrap();
    assert_eq!(questions.len(), 2, "{item}");
    assert_eq!((questions[0]["question"].as_str(), questions[0]["header"].as_str(), questions[0]["multi"].as_bool()), (Some("Which database?"), Some("Storage"), Some(false)), "{item}");
    assert_eq!(questions[0]["options"][1], json!({ "label": "SQLite", "description": "One file" }), "{item}");
    assert_eq!(questions[1]["multi"], true, "{item}");
    let request = item["request_id"].as_str().unwrap().to_string();

    // The inbox has all of it too, for a viewer that asks each in turn.
    host.command(1, &json!({ "op": "inbox", "req": 5 }));
    let inbox = c.until(&mut host, 2., "the inbox", |v| v["type"] == "inbox" && v["req"] == 5);
    let first = &inbox["items"][0];
    assert_eq!((first["word"].as_str(), first["request_id"].as_str()), (Some("question"), Some(request.as_str())), "{inbox}");
    assert!(first["options"].as_array().unwrap().is_empty(), "not answered with one key: {inbox}");
    assert_eq!(first["questions"].as_array().unwrap().len(), 2, "{inbox}");

    // No answer at all is refused, and the question stays open.
    host.command(1, &json!({ "op": "answer_question", "req": 6, "session": key, "request_id": request, "answers": { "Which database?": " " } }));
    let err = c.until(&mut host, 2., "error", |v| v["type"] == "error" && v["req"] == 6);
    assert_eq!(err["error"], "No answer was given.");

    // Every answer reaches Claude: a pick, and several joined, own words among them.
    c.mark();
    host.command(1, &json!({ "op": "answer_question", "session": key, "request_id": request,
        "answers": { "Which database?": "SQLite", "Which checks?": "Unit, a smoke test by hand" } }));
    c.until(&mut host, 15., "turn_ended", |v| v["event"] == "turn_ended");
    let replies: Vec<_> = c.of("append").iter().flat_map(|v| v["items"].as_array().unwrap().clone()).filter(|i| i["kind"] == "assistant").collect();
    assert_eq!(replies[0]["text"], r#"answered: {"Which checks?": "Unit, a smoke test by hand", "Which database?": "SQLite"}"#);
    // The feed's item says what was answered.
    let answered: Vec<_> = c.of("update").iter().flat_map(|v| v["items"].as_array().unwrap().clone()).filter(|i| i["kind"] == "permission").collect();
    assert_eq!(answered.last().unwrap()["answers"]["Which database?"], "SQLite", "{answered:?}");
    assert_eq!(answered.last().unwrap()["status"], "allowed");
}

#[test]
fn the_prompt_completes_files_and_slash_commands() {
    let t = T::new("complete");
    std::fs::create_dir_all(t.project.join("src")).unwrap();
    std::fs::write(t.project.join("src/cart.rs"), "fn main() {}\n").unwrap();
    std::fs::write(t.project.join("my notes.md"), "x\n").unwrap();
    let mut host = Host::new(t.opts());
    let mut c = client(&mut host, 1);
    host.command(1, &json!({ "op": "new", "req": 1, "cwd": t.project, "title": "C" }));
    let key = c.until(&mut host, 5., "created", |v| v["type"] == "created")["session"].as_str().unwrap().to_string();
    host.command(1, &json!({ "op": "send", "session": key, "text": "hi" }));
    c.until(&mut host, 15., "turn_ended", |v| v["event"] == "turn_ended");

    host.command(1, &json!({ "op": "files", "req": 2, "session": key }));
    let files = c.until(&mut host, 5., "files", |v| v["type"] == "files");
    let files: Vec<&str> = files["files"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(files.contains(&"@src/cart.rs") && files.contains(&"@src/") && files.contains(&"@\"my notes.md\""), "{files:?}");

    host.command(1, &json!({ "op": "commands", "req": 3, "session": key }));
    let commands = c.until(&mut host, 5., "commands", |v| v["type"] == "commands");
    let names: Vec<&str> = commands["commands"].as_array().unwrap().iter().filter_map(|c| c["name"].as_str()).collect();
    assert!(names.contains(&"compact"), "Claude's own: {names:?}");
}

#[test]
fn a_conversation_is_exported_shared_cleaned_and_carried_on_from() {
    let t = T::new("export");
    let mut host = Host::new(t.opts());
    let mut c = client(&mut host, 1);
    host.command(1, &json!({ "op": "new", "req": 1, "cwd": t.project, "title": "Cart" }));
    let key = c.until(&mut host, 5., "created", |v| v["type"] == "created")["session"].as_str().unwrap().to_string();
    host.command(1, &json!({ "op": "send", "session": key, "text": "mail ada@example.com about /Users/ada/cart" }));
    c.until(&mut host, 15., "turn_ended", |v| v["event"] == "turn_ended");

    host.command(1, &json!({ "op": "export", "req": 2, "session": key }));
    let plain = c.until(&mut host, 5., "export", |v| v["type"] == "export" && v["req"] == 2);
    let text = plain["text"].as_str().unwrap();
    assert!(text.contains("# Cart") && text.contains("ada@example.com") && text.contains("reply to mail"), "{text}");

    host.command(1, &json!({ "op": "export", "req": 3, "session": key, "shared": true }));
    let shared = c.until(&mut host, 5., "shared", |v| v["type"] == "export" && v["req"] == 3);
    let text = shared["text"].as_str().unwrap();
    assert!(text.starts_with(titan_core::export::SHARED_MARK) && !text.contains("ada@example.com") && !text.contains("/Users/ada"), "{text}");
    assert!(shared["hidden"].as_u64().unwrap() >= 1, "{shared}");

    // Someone carries on from it: a new session, the message unsent, for them to send.
    let file = t.dir.join("cart-shared.md");
    std::fs::write(&file, text).unwrap();
    let before = host.list()["sessions"].as_array().unwrap().len();
    host.command(1, &json!({ "op": "continue", "req": 4, "path": file, "cwd": t.project }));
    let made = c.until(&mut host, 5., "created", |v| v["type"] == "created" && v["req"] == 4);
    assert!(made["draft"].as_str().unwrap().starts_with("Carry on from this session, which a teammate shared: @"), "{made}");
    assert_eq!(host.list()["sessions"].as_array().unwrap().len(), before + 1);

    // Not one made by Share: refused.
    std::fs::write(t.dir.join("plain.md"), "# hi\n").unwrap();
    host.command(1, &json!({ "op": "continue", "req": 5, "path": t.dir.join("plain.md"), "cwd": t.project }));
    let refused = c.until(&mut host, 5., "refused", |v| v["type"] == "error" && v["req"] == 5);
    assert!(refused["error"].as_str().unwrap().contains("Only a shared copy"), "{refused}");
}

/// What the fake's MCP call `label` was answered, as text.
fn said(c: &mut Client, host: &mut Host, tools: &Tools, mcp: &Path, label: &str) -> String {
    c.answer(host, tools, mcp, label)["result"]["content"][0]["text"].as_str().unwrap_or_default().to_string()
}

/// A message from Titan in `key`'s feed, holding `words`.
fn told(c: &mut Client, host: &mut Host, tools: &Tools, secs: f64, key: &str, words: &str) -> String {
    let v = c.until_with(host, Some(tools), secs, words, |v| {
        v["session"] == json!(key) && v["type"] == "append" && v["items"].as_array().unwrap().iter().any(|i| i["kind"] == "user" && i["text"].as_str().is_some_and(|t| t.contains(words)))
    });
    v["items"].as_array().unwrap().iter().find_map(|i| i["text"].as_str().filter(|t| t.contains(words))).unwrap().to_string()
}

#[test]
fn a_session_schedules_listens_watches_and_says_what_matters() {
    let t = T::new("triggers");
    let (script, log) = fake_notifier(&t);
    let mut opts = t.opts();
    let mcp = t.dir.join("mcp");
    std::fs::create_dir_all(&mcp).unwrap();
    opts.env.push(("FAKE_MCP_DIR".into(), mcp.to_string_lossy().into()));
    opts.notify = Some((titand::notify::Notifier::Clickable(script), t.dir.join("titand.sock")));
    let tools = Tools::start(&t, &mut opts);
    let mut host = Host::new(opts);
    let mut c = client(&mut host, 1);
    let lead = host.create(t.project.clone(), Some("Lead".into()), None);
    let other = host.create(t.project.clone(), Some("Builder".into()), None);
    for key in [&lead, &other] {
        host.command(1, &json!({ "op": "open", "session": key }));
    }
    let call = |label: &str, tool: &str, input: Value| format!("mcp {label} {tool} {input}");

    // A timer, and its stop.
    host.command(1, &json!({ "op": "send", "session": lead, "text": call("every", "worker_schedule", json!({"task": "check CI", "every_minutes": 30})) }));
    let scheduled = said(&mut c, &mut host, &tools, &mcp, "every");
    assert!(scheduled.starts_with("Scheduled ") && scheduled.contains("every 30 min"), "{scheduled}");
    let timer = scheduled.split_whitespace().nth(1).unwrap().trim_end_matches(':').to_string();
    host.command(1, &json!({ "op": "queue", "session": lead, "text": call("stop", "worker_unschedule", json!({"id": timer})) }));
    assert_eq!(said(&mut c, &mut host, &tools, &mcp, "stop"), "Stopped.");

    // The summary shows in the list.
    host.command(1, &json!({ "op": "queue", "session": lead, "text": call("ledger", "worker_ledger", json!({"text": "Done: the cart. Next: checkout."})) }));
    assert_eq!(said(&mut c, &mut host, &tools, &mcp, "ledger"), "Updated.");
    c.until_with(&mut host, Some(&tools), 5., "the ledger in the list", |v| v["type"] == "sessions" && sessions(v).iter().any(|s| s["ledger"] == "Done: the cart. Next: checkout."));

    // worker_notify: posted though Neovim has the focus, and told in Neovim.
    c.mark();
    host.command(1, &json!({ "op": "queue", "session": lead, "text": call("note", "worker_notify", json!({"text": "The deploy is green\nmore words"})) }));
    assert_eq!(said(&mut c, &mut host, &tools, &mcp, "note"), "Posted.");
    let event = c.until_with(&mut host, Some(&tools), 5., "the notice", |v| v["event"] == "notify");
    assert_eq!(event["text"], "The deploy is green");
    let posted = notified(&log, |t| t.contains("deploy"));
    assert!(posted.contains("|-message|The deploy is green|"), "{posted}");

    // Watching another session's next turn, once.
    host.command(1, &json!({ "op": "queue", "session": lead, "text": call("watch", "worker_watch_session", json!({"task": "review what it did", "session": other})) }));
    assert!(said(&mut c, &mut host, &tools, &mcp, "watch").starts_with("Watching as "));
    host.command(1, &json!({ "op": "send", "session": other, "text": "build the cart" }));
    let text = told(&mut c, &mut host, &tools, 20., &lead, "Session finished");
    assert!(text.contains("“Builder”") && text.contains("review what it did"), "{text}");

    // A command watched: its first run takes note of what's there.
    std::fs::write(t.project.join("notes.txt"), "one\n").unwrap();
    host.command(1, &json!({ "op": "queue", "session": lead, "text": call("cmd", "worker_watch_command", json!({"task": "say what's new", "command": "cat notes.txt"})) }));
    assert!(said(&mut c, &mut host, &tools, &mcp, "cmd").contains("The first run is now"));
    let state = t.dir.join("titand/state.json");
    tick_until(&mut host, &tools, 30., "the first run noted", || std::fs::read_to_string(&state).unwrap_or_default().contains("\"seen\""));

    // Files changing in the folder, once things settle.
    host.command(1, &json!({ "op": "queue", "session": lead, "text": call("listen", "worker_listen", json!({"task": "run the tests", "glob": "*.rs"})) }));
    assert!(said(&mut c, &mut host, &tools, &mcp, "listen").starts_with("Listening as "));
    // Out of its turn, past the moments right after it.
    let quiet = Instant::now() + Duration::from_millis(3500);
    tick_until(&mut host, &tools, 10., "a quiet moment", || Instant::now() > quiet);
    std::fs::write(t.project.join("cart.rs"), "fn main() {}\n").unwrap();
    std::fs::write(t.project.join("readme.md"), "not watched\n").unwrap();
    let text = told(&mut c, &mut host, &tools, 30., &lead, "Files changed");
    assert!(text.contains("cart.rs") && !text.contains("readme.md") && text.contains("run the tests"), "{text}");
    host.shutdown();

    // After a restart, the watches are still there.
    let mut opts = t.opts();
    opts.tools = None;
    let mut host = Host::new(opts);
    let mut c = client(&mut host, 1);
    c.drain();
    let back = sessions(&c.seen[1]).iter().find(|s| s["key"] == json!(lead)).unwrap().clone();
    let checks: Vec<String> = back["checks"].as_array().unwrap().iter().map(|c| c["task"].as_str().unwrap().to_string()).collect();
    assert_eq!(checks, ["say what's new", "run the tests"], "{back:#}");
    assert_eq!(back["ledger"], "Done: the cart. Next: checkout.");
}
