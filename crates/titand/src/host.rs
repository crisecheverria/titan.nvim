//! The sessions titand hosts and the viewers that watch them, with no
//! socket in sight: `main.rs` hands it what clients send and what they
//! should get, and calls `tick` as `pace.rs` says. Tests drive it the same way.
//!
//! Every client gets the session list (`sessions`) whenever it changes,
//! and `event`s (a session waiting on the person, a turn ended) for
//! notices. A client sees a session's feed after `open`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use futures::StreamExt;
use futures::channel::mpsc::UnboundedReceiver;
use serde_json::{Value, json};
use titan_core::ClaudeHome;
use titan_core::acp::AcpAgent;
use titan_core::agentd::client::DaemonClient;
use titan_core::process::Tagged;
use titan_core::session::{AgentSession, Effort, PermissionAnswer, PermissionMode, SessionEvent};
use titan_core::state::{SavedAgent, SavedRole};
use titan_core::workers::{self, Decision, Facts, OwedReport, ReportWatch};

use crate::store::{self, Stored, Stored1};
use crate::wire::{self, Sent, now_ms};

pub struct Options {
    pub state_file: PathBuf,
    /// Titan GPUI's `state.json`, taken in when titand has none of its own.
    pub import_from: Option<PathBuf>,
    /// `claude` to run, when not the one found (a test's stand-in).
    pub claude: Option<PathBuf>,
    pub env: Vec<(String, String)>,
    /// titan-agentd, so sessions outlive titand. None: titand's own children.
    pub daemon: Option<Arc<DaemonClient>>,
    /// `titan-mcp`, Titan's tools for its sessions, and the socket where
    /// titand answers them; None: sessions get Claude Code's tools only.
    pub tools: Option<(PathBuf, PathBuf)>,
    /// Where titand answers titan_do and titan_panes (shells in Rex); None:
    /// sessions aren't offered them.
    pub control: Option<PathBuf>,
    /// Where titand keeps its Spaces.
    pub spaces_file: PathBuf,
    /// Titan GPUI's Spaces, taken in.
    /// Chrome DevTools MCP, the sessions' browser; None: no browser.
    pub browser: Option<crate::browser::Browser>,
    /// macOS notifications, and titand's socket for a click's
    /// `titand show`; None: none.
    pub notify: Option<(crate::notify::Notifier, PathBuf)>,
}

/// What a session is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Conversation,
    /// A task from another session; no workers of its own.
    Worker,
    /// A Space's session: it does the work in the Space's worktree, and
    /// leads workers as a conversation does.
    SpaceAgent,
}

/// What titand tells its sessions in place of Titan's words: they show in
/// Neovim, where no picture or diagram is drawn.
pub const PROMPT: &str = "You are running inside Titan, shown in Neovim: this conversation is a feed in a Neovim \
buffer, as text and Markdown. Pictures, HTML pages and diagrams are not drawn there, so describe what matters in \
words, and give paths as `path:line` so the user can jump to them. When you finish a task or an investigation, end \
with a short summary, in simple terms, of what you did and what you found.";

pub(crate) struct Hosted {
    pub(crate) key: String,
    pub(crate) session: AgentSession,
    rx: UnboundedReceiver<Tagged>,
    updated: f64,
    pub(crate) unseen: bool,
    /// A worker: the session that started it, which its reports go to.
    pub(crate) parent: Option<String>,
    /// The report it still owes its parent.
    pub(crate) watch: Option<ReportWatch>,
    /// Its timers and watches (`triggers.rs`).
    pub(crate) schedules: Vec<titan_core::workers::Schedule>,
    /// What it says its workers are doing (worker_ledger).
    pub(crate) ledger: Option<String>,
    /// The turn a watch started: it ends with no notification.
    pub(crate) quiet: bool,
}

struct Client {
    out: Sender<String>,
    views: HashMap<String, Sent>,
    /// Whether its Neovim has the focus (as it last said; yes until it says).
    focused: bool,
    /// Its Neovim's block in Rex.
    block: Option<String>,
}

pub struct Host {
    pub(crate) opts: Options,
    pub(crate) sessions: Vec<Hosted>,
    /// Rex, for the panes sessions open; None when it isn't installed.
    pub(crate) rex: Option<crate::rex::Rex>,
    /// The panes sessions opened in Rex.
    pub(crate) panes: Vec<crate::panes::Opened>,
    /// Questions for the person, by id.
    pub(crate) asks: HashMap<u64, crate::panes::Ask>,
    pub(crate) next_ask: u64,
    /// The Rex block of the Neovim last used: new panes open beside it.
    pub(crate) anchor: Option<String>,
    pub(crate) spaces: crate::spaces::Store,
    spaces_listed: Value,
    /// A client asked titand to end (`quit`): see `quitting`.
    pub(crate) quit: bool,
    pub(crate) triggers: crate::triggers::Engine,
    /// Boards being read for a client: (client, its request's id, the answer).
    boards: Vec<(u64, Value, std::sync::mpsc::Receiver<Value>)>,
    clients: HashMap<u64, Client>,
    /// Woken when a session says something, for a tick to take it in.
    waker: Waker,
    listed: Value,
    saved: Vec<u8>,
    last_save: Instant,
    /// The last save failed, and that was said.
    save_failed: bool,
}

fn line(v: &Value) -> String {
    format!("{v}\n")
}

impl Host {
    pub fn new(opts: Options) -> Self {
        let stored = match store::load(&opts.state_file) {
            Some(s) => s.sessions,
            None => opts.import_from.as_deref().map(store::import).unwrap_or_default(),
        };
        let spaces = crate::spaces::load(&opts.spaces_file);
        let mut host = Self {
            opts,
            sessions: Vec::new(),
            rex: crate::rex::Rex::find(),
            panes: Vec::new(),
            asks: HashMap::new(),
            next_ask: 0,
            anchor: None,
            spaces,
            spaces_listed: Value::Null,
            quit: false,
            triggers: Default::default(),
            boards: Vec::new(),
            clients: HashMap::new(),
            waker: Waker::noop().clone(),
            listed: Value::Null,
            saved: Vec::new(),
            last_save: Instant::now(),
            save_failed: false,
        };
        for s in stored {
            host.restore(s);
        }
        host.save(true);
        host.save_spaces();
        host
    }

    /// What every session of titand's starts with: its words, its tools
    /// (a worker gets no workers of its own), and where it runs.
    pub(crate) fn prepare(&self, session: &mut AgentSession, key: &str, kind: Kind) {
        let worker = kind == Kind::Worker;
        if let Some(claude) = &self.opts.claude {
            session.executable = Some(claude.clone());
        }
        for (k, v) in &self.opts.env {
            session.env.insert(k.clone(), v.clone());
        }
        session.env.insert("TITAN_PANE".into(), key.into());
        // `titan do` and `titan panes` from its shell commands come here, not
        // to Titan GPUI.
        if let Some(control) = &self.opts.control {
            session.env.insert("TITAN_SOCKET".into(), control.to_string_lossy().into_owned());
        }
        session.daemon = self.opts.daemon.clone();
        let mut prompt = vec![PROMPT.to_string()];
        if titan_core::executable::find_quick("rg").is_some() {
            prompt.push(titan_core::session::RIPGREP_PROMPT.into());
        }
        if let Some((helper, socket)) = &self.opts.tools {
            let offer = titan_core::control::tools::Offer {
                pane: Some(key.into()),
                control: self.opts.control.as_ref().map(|c| c.to_string_lossy().into_owned()),
                session_tools: true,
                workers: !worker,
                ..Default::default()
            };
            let config = titan_core::control::tools::mcp_config(key, helper, socket, &offer);
            session.extra_args = vec!["--mcp-config".into(), config, "--allowedTools".into(), titan_core::control::tools::read_only().join(",")];
            if let (Some(_), Some(rex)) = (&self.opts.control, &self.rex) {
                prompt.push(crate::panes::prompt(rex));
            }
            prompt.push(titan_core::session_tools::PROMPT.into());
            if !worker {
                prompt.push(workers::prompt());
            }
        }
        match &self.opts.browser {
            Some(_) if has_own_browser(session) => prompt.push(crate::browser::PROMPT.into()),
            Some(browser) => {
                let at = session.extra_args.iter().position(|a| a == "--mcp-config").map(|i| i + 1);
                let config = crate::browser::add_to(at.map(|i| session.extra_args[i].as_str()), browser);
                match at {
                    Some(i) => session.extra_args[i] = config,
                    None => session.extra_args.extend(["--mcp-config".into(), config]),
                }
                match session.extra_args.iter().position(|a| a == "--allowedTools").map(|i| i + 1) {
                    Some(i) => session.extra_args[i] = format!("{},{}", session.extra_args[i], crate::browser::READ_ONLY.join(",")),
                    None => session.extra_args.extend(["--allowedTools".into(), crate::browser::READ_ONLY.join(",")]),
                }
                prompt.push(crate::browser::PROMPT.into());
            }
            None => prompt.push(crate::browser::MISSING.into()),
        }
        if kind == Kind::SpaceAgent {
            prompt.push(crate::spaces::prompt(self.opts.tools.is_some()));
        }
        session.system_prompt = prompt.join(" ");
    }

    /// Back as it was: its history shown, its Claude attached again when
    /// titan-agentd kept it running, else started when next used.
    fn restore(&mut self, s: Stored1) {
        let a = &s.agent;
        let home = ClaudeHome { root: PathBuf::from(&a.home_root), config_dir_override: a.config_dir_override.as_ref().map(PathBuf::from) };
        let (home, running, said) = self.comes_back(a, home);
        let parent = match &a.role {
            Some(SavedRole::Worker { parent, .. }) => Some(parent.clone()),
            _ => None,
        };
        let mut session = AgentSession::new(a.cwd.as_ref().map(PathBuf::from), a.conversation.clone(), home);
        let kind = if parent.is_some() {
            Kind::Worker
        } else if self.spaces.of_agent(&a.key).is_some() {
            Kind::SpaceAgent
        } else {
            Kind::Conversation
        };
        session.acp = a.acp_agent.as_deref().and_then(AcpAgent::parse);
        self.prepare(&mut session, &a.key, kind);
        session.model_choice = a.model.clone();
        session.effort_choice = a.effort();
        if let Some(mode) = a.mode() {
            session.permission_mode = mode;
        }
        session.title = a.title.clone();
        session.profile = a.profile.unwrap_or_default();
        session.launched_with = a.launched_with.clone();
        session.tainted = a.tainted.clone();
        let Some(rx) = session.take_receiver() else {
            return;
        };
        match running {
            Some(id) if session.daemon.is_some() => session.reattach(id),
            _ => session.start(false),
        }
        if let Some(said) = said {
            session.notice(said);
        }
        let watch = a.owed_report.as_ref().filter(|o| Some(&o.parent_key) == parent.as_ref()).map(|o| o.watch.clone().brought_back());
        self.sessions.push(Hosted {
            key: a.key.clone(),
            session,
            rx,
            updated: s.updated,
            unseen: s.unseen,
            parent,
            watch,
            schedules: a.schedules.clone(),
            ledger: a.ledger.clone(),
            quiet: false,
        });
    }

    fn saved(&self) -> Stored {
        let sessions = self
            .sessions
            .iter()
            .map(|h| {
                let s = &h.session;
                let agent = SavedAgent {
                    id: 0,
                    key: h.key.clone(),
                    cwd: s.cwd.as_ref().map(|c| c.to_string_lossy().into_owned()),
                    conversation: s.conversation_id().map(String::from).or_else(|| s.claude_session_id.clone()).or_else(|| s.resume_id.clone()),
                    home_root: s.home.root.to_string_lossy().into_owned(),
                    config_dir_override: s.home.config_dir_override.as_ref().map(|p| p.to_string_lossy().into_owned()),
                    permission_mode: s.permission_mode.flag().into(),
                    model: s.model_choice.clone(),
                    effort: s.effort_choice.map(|e| e.as_str().to_string()),
                    title: s.title.clone(),
                    daemon_id: s.daemon_id().map(|d| d.to_string()),
                    launched_with: s.launched_with.clone(),
                    tainted: s.tainted.clone(),
                    acp_agent: s.acp.map(|a| a.key().to_string()),
                    profile: (s.profile == titan_core::PaneProfile::Lean).then_some(titan_core::PaneProfile::Lean),
                    role: h.parent.clone().map(|parent| SavedRole::Worker { parent, sandbox: None }),
                    owed_report: h.parent.clone().zip(h.watch.as_ref()).map(|(parent, w)| OwedReport { parent_key: parent, watch: w.saved() }),
                    schedules: h.schedules.clone(),
                    ledger: h.ledger.clone(),
                    ..Default::default()
                };
                Stored1 { agent, updated: h.updated, unseen: h.unseen }
            })
            .collect();
        Stored { version: store::VERSION, sessions }
    }

    /// Written when it changed, at most once a second unless `now`.
    fn save(&mut self, now: bool) {
        if !now && self.last_save.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.last_save = Instant::now();
        let data = store::encode(&self.saved());
        if data != self.saved {
            match store::write(&data, &self.opts.state_file) {
                Ok(()) => {
                    self.saved = data;
                    self.save_failed = false;
                }
                // Tried again at the next save; said once until one works.
                Err(e) => {
                    if !self.save_failed {
                        eprintln!("titand: couldn't save {}: {e}", self.opts.state_file.display());
                    }
                    self.save_failed = true;
                }
            }
        }
    }

    /// What to wake when a session says something, from the next tick on.
    pub fn wake_with(&mut self, waker: Waker) {
        self.waker = waker;
    }

    /// A client waits for something read on a thread, which wakes nobody.
    pub fn awaits(&self) -> bool {
        !self.boards.is_empty()
    }

    /// A client asked titand to end, as `:Titan restart` does before it
    /// starts the build on disk. Whoever runs the host shuts it down.
    pub fn quitting(&self) -> bool {
        self.quit
    }

    /// Lets go of every session, as quitting does: those in titan-agentd
    /// keep running, and the next titand attaches to them again.
    pub fn shutdown(&mut self) {
        self.save(true);
        for h in &mut self.sessions {
            h.session.detach();
        }
    }

    pub fn list(&self) -> Value {
        let now = std::time::SystemTime::now();
        let sessions: Vec<Value> = self
            .sessions
            .iter()
            .map(|h| {
                let s = &h.session;
                let (state, why) = wire::state(&s.state);
                json!({
                    "key": h.key,
                    "title": s.title.clone().unwrap_or_else(|| s.display_name()),
                    "cwd": s.cwd,
                    "state": state,
                    "why": why,
                    "needs_you": wire::needs_you(s),
                    "unseen": h.unseen,
                    "activity": s.activity,
                    "updated": h.updated,
                    "agent": s.agent_name(),
                    "model": wire::model(s),
                    "parent": h.parent,
                    "space": self.spaces.of_agent(&h.key).map(|sp| sp.name.clone()),
                    "ledger": h.ledger,
                    "checks": h.schedules.iter().map(|s| json!({ "id": s.id, "when": s.when(now), "task": s.task })).collect::<Vec<_>>(),
                })
            })
            .collect();
        json!({ "type": "sessions", "sessions": sessions })
    }

    pub(crate) fn client_count(&self) -> usize {
        self.clients.len()
    }

    pub(crate) fn broadcast(&mut self, v: &Value) {
        let text = line(v);
        self.clients.retain(|_, c| c.out.send(text.clone()).is_ok());
    }

    pub fn join(&mut self, id: u64, out: Sender<String>) {
        let mut hello = line(&json!({ "type": "hello", "t": now_ms(), "version": 1 })) + &line(&self.list());
        for ask in self.open_asks() {
            hello.push_str(&line(&ask));
        }
        let _ = out.send(hello);
        self.clients.insert(id, Client { out, views: HashMap::new(), focused: true, block: None });
    }

    /// The client's Neovim's own block, in the shells titand uses.
    fn block_of(&self, c: &Value) -> Option<String> {
        let field = self.rex.as_ref().map_or("rex_block", |r| r.anchor_field());
        c[field].as_str().filter(|b| !b.is_empty()).map(String::from)
    }

    /// Brings the session forward: Rex on the Neovim used last, and its
    /// feed opened there (else in every Neovim, the one in front taking it).
    pub fn show(&mut self, key: &str) {
        let last = self.anchor.clone();
        let target = self.clients.iter().find(|(_, c)| c.block.is_some() && c.block == last).map(|(id, _)| *id);
        let v = json!({ "type": "show", "session": key });
        match target {
            Some(id) => self.reply(id, v),
            None => self.broadcast(&v),
        }
        if let (Some(rex), Some(block)) = (self.rex.clone(), last) {
            std::thread::spawn(move || rex.focus(&block));
        }
    }

    /// A session's worker_notify: posted now, focused or not, as news in
    /// every Neovim too.
    pub(crate) fn announce(&mut self, key: &str, message: &str) {
        let Some(h) = self.hosted(key) else { return };
        h.unseen = true;
        let title = h.session.title.clone().unwrap_or_else(|| h.session.display_name());
        if let Some((notifier, socket)) = &self.opts.notify {
            notifier.post(key, &title, message, &crate::notify::on_click(socket, key));
        }
        self.broadcast(&json!({ "type": "event", "t": now_ms(), "session": key, "title": title, "event": "notify", "text": message }));
    }

    pub fn leave(&mut self, id: u64) {
        self.clients.remove(&id);
    }

    fn reply(&self, client: u64, v: Value) {
        if let Some(c) = self.clients.get(&client) {
            let _ = c.out.send(line(&v));
        }
    }

    pub(crate) fn hosted(&mut self, key: &str) -> Option<&mut Hosted> {
        self.sessions.iter_mut().find(|h| h.key == key)
    }

    /// Session `key` closed and forgotten; false when there is none.
    pub(crate) fn end_session(&mut self, key: &str) -> bool {
        let Some(at) = self.sessions.iter().position(|h| h.key == key) else { return false };
        let mut h = self.sessions.remove(at);
        h.session.close();
        for cl in self.clients.values_mut() {
            cl.views.remove(key);
        }
        self.save(true);
        true
    }

    /// Session `key`'s folder, sent with "created" so Neovim can move the tab
    /// there before the session list names it (a Space's worktree).
    fn session_cwd(&self, key: &str) -> Option<PathBuf> {
        self.sessions.iter().find(|h| h.key == key).and_then(|h| h.session.cwd.clone())
    }

    /// A new session in `cwd`, as the account owning that folder.
    pub fn create(&mut self, cwd: PathBuf, title: Option<String>, text: Option<&str>) -> String {
        self.create_with(None, cwd, title, text)
    }

    /// The same with another agent than Claude, called by its name until it
    /// is given a title.
    pub fn create_with(&mut self, acp: Option<AcpAgent>, cwd: PathBuf, title: Option<String>, text: Option<&str>) -> String {
        let title = title.or_else(|| acp.map(|a| a.name().into()));
        let home = titan_core::accounts::Accounts::load().for_folder(&cwd).map(|a| a.home()).unwrap_or_else(ClaudeHome::current);
        self.start_session(Start { cwd, home, title, text: text.map(String::from), parent: None, model: None, effort: None, resume: None, kind: Kind::Conversation, acp })
    }

    pub(crate) fn start_session(&mut self, start: Start) -> String {
        let key = titan_core::control::new_key();
        let resuming = start.resume.is_some();
        let mut session = AgentSession::new(Some(start.cwd), start.resume, start.home);
        session.acp = start.acp;
        self.prepare(&mut session, &key, start.kind);
        session.title = start.title;
        if start.model.is_some() {
            session.model_choice = start.model;
        }
        if start.effort.is_some() {
            session.effort_choice = start.effort;
        }
        let rx = session.take_receiver().expect("a fresh session");
        // A conversation carried on shows its history, and starts Claude
        // with the next message.
        session.start(!resuming);
        let text = start.text.filter(|t| !t.trim().is_empty());
        if let Some(text) = &text {
            session.send(text, Vec::new());
        }
        let watch = start.parent.as_ref().map(|_| ReportWatch::new(text.as_deref().unwrap_or(""), session.in_turn(), None, false));
        self.sessions.push(Hosted { key: key.clone(), session, rx, updated: now_ms(), unseen: false, parent: start.parent, watch, schedules: Vec::new(), ledger: None, quiet: false });
        self.save(true);
        key
    }

    /// Workers that finished, failed or wait on the person: told to the
    /// session that started them, as a message it takes in when its turn
    /// allows. A parent that is gone hears nothing.
    fn report_workers(&mut self) {
        let mut reports: Vec<(String, String)> = Vec::new();
        let loading: Vec<String> = self.sessions.iter().filter(|h| h.session.history_loading).map(|h| h.key.clone()).collect();
        for h in &mut self.sessions {
            let (Some(parent), Some(watch)) = (h.parent.clone(), h.watch.as_mut()) else {
                continue;
            };
            let s = &h.session;
            let facts = Facts {
                in_turn: s.in_turn(),
                request_id: s.pending_request().map(|r| r.id.clone()),
                request_tool: s.pending_request().map(|r| r.tool_name.clone()),
                needs_trust: s.needs_trust,
                failed: matches!(s.state, titan_core::AgentState::Error(_)),
                last_asked: workers::last_asked(&s.items).map(String::from),
                catching_up: s.history_loading || loading.contains(&parent),
                process_gone: !s.is_alive(),
                blocked: workers::blocked(&s.items),
            };
            let reason = match watch.next(&facts) {
                Decision::Wait => continue,
                Decision::Tell(reason) => reason,
                Decision::End(reason) => {
                    h.watch = None;
                    reason
                }
            };
            let text = workers::report(&reason, &s.display_name(), &h.key, None, workers::last_reply(&s.items), workers::REPLY_LIMIT);
            reports.push((parent, text));
        }
        for (parent, text) in reports {
            if let Some(p) = self.hosted(&parent) {
                p.session.queue(&text, Vec::new());
            }
        }
    }

    /// A session's workflow runs (`workflows`), or one agent's
    /// conversation in one (`workflow_agent`: `run`, `agent`), read on a
    /// thread from its conversation's folder (titan_core::workflows).
    fn workflows(&mut self, client: u64, c: &Value) {
        let (op, key) = (c["op"].as_str().unwrap_or_default(), c["session"].as_str().unwrap_or_default());
        let req = c.get("req").cloned().unwrap_or(Value::Null);
        let Some(h) = self.sessions.iter().find(|h| h.key == key) else {
            return self.reply(client, json!({ "type": "error", "req": req, "op": op, "error": "There is no such session." }));
        };
        let s = &h.session;
        if s.acp.is_some() {
            return self.reply(client, json!({ "type": op, "req": req, "runs": [], "text": format!("{} has no workflows: they are Claude Code's.", s.agent_name()) }));
        }
        let (Some(id), Some(cwd)) = (s.claude_session_id.clone().or_else(|| s.resume_id.clone()), s.cwd.clone()) else {
            return self.reply(client, json!({ "type": op, "req": req, "runs": [], "text": "This session hasn't started a conversation yet." }));
        };
        let home = s.home.clone();
        let agent = (op == "workflow_agent").then(|| (c["run"].as_str().unwrap_or_default().to_string(), c["agent"].as_str().unwrap_or_default().to_string()));
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let folder = titan_core::workflows::folder_of(&id, &cwd, &home);
            let _ = tx.send(match agent {
                None => json!({ "type": "workflows", "runs": folder.map(|f| titan_core::workflows::runs(&f)).unwrap_or_default() }),
                Some((run, agent)) => json!({ "type": "workflow_agent", "text": titan_core::workflows::agent_text(folder.as_deref(), &run, &agent) }),
            });
        });
        self.boards.push((client, req, rx));
    }

    pub fn command(&mut self, client: u64, c: &Value) {
        let op = c["op"].as_str().unwrap_or_default();
        let key = c["session"].as_str().unwrap_or_default().to_string();
        let req = c.get("req").cloned().unwrap_or(Value::Null);
        let fail = |host: &Self, why: &str| host.reply(client, json!({ "type": "error", "req": req, "op": op, "error": why }));
        match op {
            "list" => self.reply(client, self.list()),
            "quit" => {
                self.quit = true;
                self.reply(client, json!({ "type": "ok", "req": req, "op": op }));
            }
            "spaces" => {
                let mut v = self.spaces_list();
                v["req"] = req.clone();
                self.reply(client, v);
            }
            "export" => {
                let (tx, rx) = std::sync::mpsc::channel();
                self.export(&key, c["shared"].as_bool().unwrap_or(false), c["pictures"].as_bool().unwrap_or(false), tx);
                self.boards.push((client, req, rx));
            }
            "continue" => {
                let path = PathBuf::from(c["path"].as_str().unwrap_or_default());
                let cwd = c["cwd"].as_str().map(PathBuf::from).filter(|p| p.is_dir()).unwrap_or_else(titan_core::paths::home_dir);
                match self.continue_shared(&path, cwd) {
                    Ok((session, draft)) => self.reply(client, json!({ "type": "created", "req": req, "session": session, "draft": draft })),
                    Err(why) => fail(self, &why),
                }
            }
            // What the prompt completes: the folder's files and folders as
            // @mentions (titan-core's, as Titan GPUI's composer lists them),
            // and the session's slash commands.
            "files" => {
                let Some(cwd) = self.sessions.iter().find(|h| h.key == key).and_then(|h| h.session.cwd.clone()) else {
                    return fail(self, "There is no such session.");
                };
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let files: Vec<String> = titan_core::mentions::list(&cwd).iter().map(titan_core::mentions::mention).collect();
                    let _ = tx.send(json!({ "type": "files", "files": files }));
                });
                self.boards.push((client, req, rx));
            }
            "commands" => {
                let Some(h) = self.sessions.iter().find(|h| h.key == key) else { return fail(self, "There is no such session.") };
                // Titan's own (is_titans) are the app's to answer, not Claude's.
                let commands: Vec<Value> = h
                    .session
                    .commands
                    .iter()
                    .filter(|c| !c.is_titans)
                    .map(|c| json!({ "name": c.name, "description": c.description, "hint": c.argument_hint }))
                    .collect();
                self.reply(client, json!({ "type": "commands", "req": req, "commands": commands }));
            }
            // The session's MCP servers as Claude reported them at its start,
            // with the folder and Claude account a `claude` to sign in to one
            // runs as (config_dir null: the default login).
            "mcp" => {
                let Some(h) = self.sessions.iter().find(|h| h.key == key) else { return fail(self, "There is no such session.") };
                let s = &h.session;
                let servers: Vec<Value> = s.mcp_servers.iter().map(|m| json!({ "name": m.name, "status": m.status, "tools": m.tools })).collect();
                self.reply(
                    client,
                    json!({
                        "type": "mcp", "req": req, "servers": servers,
                        "started": s.claude_session_id.is_some(),
                        "cwd": s.cwd, "config_dir": s.home.config_dir_override,
                    }),
                );
            }
            // The session's workflow runs, as Claude Code's /workflows
            // would show them, which stream-json can't open: read from its
            // conversation's folder (titan_core::workflows).
            "workflows" | "workflow_agent" => self.workflows(client, c),
            "inbox" => {
                let mut v = self.inbox();
                v["req"] = req.clone();
                self.reply(client, v);
            }
            "new_space" => {
                let (name, goal) = (c["name"].as_str().unwrap_or_default(), c["goal"].as_str().unwrap_or_default());
                let Some(folder) = c["folder"].as_str() else {
                    return fail(self, "new_space needs a folder: the project's");
                };
                match self.new_space(name, goal, folder) {
                    Ok((space, session)) => {
                        let cwd = self.session_cwd(&session);
                        self.reply(client, json!({ "type": "created", "req": req, "space": space, "session": session, "cwd": cwd }))
                    }
                    Err(why) => fail(self, &why),
                }
            }
            "delete_space" => match self.delete_space(c["space"].as_str().unwrap_or_default(), c["worktree"].as_bool().unwrap_or(false)) {
                Ok(()) => self.reply(client, json!({ "type": "deleted", "req": req })),
                Err(why) => fail(self, &why),
            },
            "open_space" => match self.open_space(c["space"].as_str().unwrap_or_default()) {
                Ok(session) => {
                    let cwd = self.session_cwd(&session);
                    self.reply(client, json!({ "type": "created", "req": req, "session": session, "cwd": cwd }))
                }
                Err(why) => fail(self, &why),
            },
            "board" => {
                let (tx, rx) = std::sync::mpsc::channel();
                self.space_board(c["space"].as_str().unwrap_or_default(), tx);
                self.boards.push((client, req, rx));
            }
            // Where the client's Neovim is in Rex (REX_BLOCK) or tmux
            // (TMUX_PANE): panes open beside it.
            "here" => self.anchor = self.block_of(&c),
            // Its Neovim gained or lost the focus: notifications go out while
            // none has it, and new panes open beside the one that has.
            "focus" => {
                let focused = c["focused"].as_bool().unwrap_or(true);
                let block = self.block_of(&c);
                if let Some(cl) = self.clients.get_mut(&client) {
                    cl.focused = focused;
                    cl.block = block.clone().or(cl.block.take());
                }
                if focused && block.is_some() {
                    self.anchor = block;
                }
            }
            // A notification was clicked: Rex forward on the Neovim used
            // last, and the session opened there.
            "show" => {
                let Some(key) = c["session"].as_str().filter(|k| self.hosted(k).is_some()).map(String::from) else {
                    return fail(self, "There is no such session.");
                };
                self.show(&key);
            }
            "answer" => self.answer_ask(c["ask"].as_u64().unwrap_or_default(), c["answer"].as_str().unwrap_or("deny")),
            "new" => {
                let cwd = c["cwd"].as_str().map(PathBuf::from).unwrap_or_else(titan_core::paths::home_dir);
                if !cwd.is_dir() {
                    return fail(self, &format!("no folder {}", cwd.display()));
                }
                let acp = match other_agent(c) {
                    Ok(acp) => acp,
                    Err(why) => return fail(self, &why),
                };
                let key = self.create_with(acp, cwd, c["title"].as_str().map(String::from), c["text"].as_str());
                self.reply(client, json!({ "type": "created", "req": req, "session": key }));
            }
            "open" => {
                if self.hosted(&key).is_none() {
                    return fail(self, "no such session");
                }
                if let Some(cl) = self.clients.get_mut(&client) {
                    cl.views.insert(key, Sent::default());
                }
            }
            "close_view" => {
                if let Some(cl) = self.clients.get_mut(&client) {
                    cl.views.remove(&key);
                }
            }
            "end" => {
                if !self.end_session(&key) {
                    return fail(self, "no such session");
                }
            }
            _ => {
                let Some(h) = self.hosted(&key) else {
                    return fail(self, "no such session");
                };
                let s = &mut h.session;
                match op {
                    "send" => s.send(c["text"].as_str().unwrap_or_default(), wire::attachments(&c)),
                    "queue" => s.queue(c["text"].as_str().unwrap_or_default(), wire::attachments(&c)),
                    "interrupt" => s.interrupt(),
                    "trust" => s.trust_and_start(),
                    "seen" => {
                        h.unseen = false;
                        if let Some((notifier, _)) = &self.opts.notify {
                            notifier.remove(&key);
                        }
                    }
                    "allow" | "allow_always" | "deny" => {
                        let answer = match op {
                            "allow" => PermissionAnswer::Allow,
                            "allow_always" => PermissionAnswer::AllowAlways,
                            _ => PermissionAnswer::Deny,
                        };
                        s.answer(c["request_id"].as_str().unwrap_or_default(), answer);
                    }
                    // An AskUserQuestion answered: `answers` has each
                    // question's text and what was picked or written for
                    // it; `question` and `label` answer a single one.
                    "answer_question" => {
                        let mut answers = serde_json::Map::new();
                        match c["answers"].as_object() {
                            Some(given) => answers.extend(given.iter().filter(|(_, a)| a.as_str().is_some_and(|a| !a.trim().is_empty())).map(|(q, a)| (q.clone(), a.clone()))),
                            None => {
                                answers.insert(c["question"].as_str().unwrap_or_default().into(), json!(c["label"].as_str().unwrap_or_default()));
                            }
                        }
                        if answers.is_empty() {
                            return fail(self, "No answer was given.");
                        }
                        s.answer(c["request_id"].as_str().unwrap_or_default(), PermissionAnswer::Answers(answers));
                    }
                    "allow_blocked" => s.allow_blocked(c["item"].as_u64().unwrap_or_default(), c["once"].as_bool().unwrap_or(true)),
                    "model" => s.set_model(c["model"].as_str().unwrap_or_default()),
                    "effort" => match c["effort"].as_str().and_then(Effort::parse) {
                        Some(e) => s.set_effort(e),
                        None => return fail(self, "effort is low, medium, high, xhigh or max"),
                    },
                    "mode" => match PermissionMode::ALL.into_iter().find(|m| Some(m.flag()) == c["mode"].as_str()) {
                        Some(m) => s.set_permission_mode(m),
                        None => return fail(self, "unknown mode"),
                    },
                    "rename" => s.title = c["title"].as_str().map(String::from),
                    // The person stops one of its timers or watches.
                    "unschedule" => {
                        let id = c["id"].as_str().unwrap_or_default();
                        if !h.schedules.iter().any(|s| s.id == id) {
                            return fail(self, "It has no check with that id.");
                        }
                        h.schedules.retain(|s| s.id != id);
                    }
                    _ => return fail(self, &format!("unknown op {op:?}")),
                }
                self.reply(client, json!({ "type": "ok", "req": req, "op": op }));
            }
        }
    }

    /// Takes in what Claude said, and tells each client what changed.
    pub fn tick(&mut self) {
        let mut events = Vec::new();
        let mut notices = Vec::new();
        let mut cx = Context::from_waker(&self.waker);
        for h in &mut self.sessions {
            while let Poll::Ready(Some(e)) = h.rx.poll_next_unpin(&mut cx) {
                h.session.receive(e);
            }
            for e in h.session.take_events() {
                let (what, text) = match e {
                    SessionEvent::Waiting(t) => ("waiting", t),
                    SessionEvent::TurnEnded { failure, took } => {
                        h.updated = now_ms();
                        // A watch's turn is news only when it says so (worker_notify).
                        if std::mem::take(&mut h.quiet) && failure.is_none() {
                            continue;
                        }
                        h.unseen = true;
                        ("turn_ended", failure.unwrap_or_else(|| format!("{:.0}s", took.as_secs_f64())))
                    }
                    SessionEvent::Handoff(t) => ("handoff", t),
                    SessionEvent::Fork(_, t) => ("fork", t),
                };
                let title = h.session.title.clone().unwrap_or_else(|| h.session.display_name());
                if let Some(body) = notice_of(what, &text, h.parent.is_some()) {
                    notices.push((h.key.clone(), title.clone(), body));
                }
                events.push(json!({ "type": "event", "t": now_ms(), "session": h.key, "title": title, "event": what, "text": text }));
            }
        }
        if let Some((notifier, socket)) = &self.opts.notify
            && !self.clients.values().any(|c| c.focused)
        {
            for (key, title, body) in notices {
                notifier.post(&key, &title, &body, &crate::notify::on_click(socket, &key));
            }
        }
        self.report_workers();
        self.run_triggers();
        self.expire_asks();
        self.note_space_conversations();
        let mut done = Vec::new();
        self.boards.retain(|(client, req, rx)| match rx.try_recv() {
            Ok(mut board) => {
                board["req"] = req.clone();
                done.push((*client, board));
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => true,
            Err(_) => false,
        });
        for (client, board) in done {
            self.reply(client, board);
        }
        let spaces = self.spaces_list();
        if spaces != self.spaces_listed {
            self.broadcast(&spaces);
            self.spaces_listed = spaces;
        }
        let list = self.list();
        let list_changed = list != self.listed;
        let sessions = &self.sessions;
        self.clients.retain(|_, cl| {
            let mut out = String::new();
            for (key, sent) in cl.views.iter_mut() {
                if let Some(h) = sessions.iter().find(|h| &h.key == key) {
                    for l in wire::changes(key, &h.session, sent) {
                        out.push_str(&line(&l));
                    }
                }
            }
            if list_changed {
                out.push_str(&line(&list));
            }
            for e in &events {
                out.push_str(&line(e));
            }
            out.is_empty() || cl.out.send(out).is_ok()
        });
        if list_changed {
            self.listed = list;
        }
        self.save(false);
    }
}

/// Whether the session's account brings the browser itself; another
/// agent's MCP servers aren't the Claude account's.
fn has_own_browser(session: &AgentSession) -> bool {
    session.acp.is_none() && crate::browser::account_has_it(&session.home)
}

/// The agent a `new` asks for by its key (`agent`: `antigravity`,
/// `mistral`); None for Claude.
fn other_agent(c: &Value) -> Result<Option<AcpAgent>, String> {
    let Some(key) = c["agent"].as_str() else { return Ok(None) };
    AcpAgent::PROVIDERS.into_iter().find(|a| a.key() == key).map(Some).ok_or_else(|| format!("There is no agent {key}."))
}

/// A session to start.
pub(crate) struct Start {
    pub cwd: PathBuf,
    pub home: ClaudeHome,
    pub title: Option<String>,
    /// Its first message.
    pub text: Option<String>,
    /// A worker's parent, by key.
    pub parent: Option<String>,
    pub model: Option<String>,
    pub effort: Option<Effort>,
    /// A conversation to carry on.
    pub resume: Option<String>,
    pub kind: Kind,
    /// Another agent than Claude; None for Claude.
    pub acp: Option<AcpAgent>,
}

/// What a notification says of a session's event `what`, if it tells one:
/// it needs you, or it finished. A worker's ending is its parent's news,
/// told in its report.
fn notice_of(what: &str, text: &str, is_worker: bool) -> Option<String> {
    match what {
        "waiting" => Some(format!("Needs you: {text}")),
        "turn_ended" if !is_worker => Some(format!("Finished ({text})")),
        _ => None,
    }
}
