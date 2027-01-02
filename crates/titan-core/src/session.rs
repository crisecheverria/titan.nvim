//! A Claude Code session that is not a terminal (Swift's `AgentSession`).
//!
//! Claude runs the way the desktop app runs it: `claude -p` with
//! stream-json in and out over pipes, and the feed is built from the
//! structured messages. Verified by Swift Titan against claude 2.1.x: the
//! process lives across turns while stdin is open, and emits `system/init`,
//! `assistant`, `user` (tool results, and the person's own messages echoed
//! with `--replay-user-messages`), `stream_event` deltas and one `result`
//! per turn.
//!
//! The session is plain state: it never blocks and owns no thread. Output
//! arrives as `Tagged` events from the process's threads; whoever drives
//! the session (the feed view, a test) hands them to `receive`, in order.

mod background;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use serde_json::{Map, Value, json};

use crate::agentd::client::DaemonClient;
use crate::chrome::Weight;
use crate::compact_ahead;
use crate::agentd::wire::{self, Id, Message};
use crate::executable;
use crate::feed::{self, Attachment, BlockedAction, FeedItem, ItemKind, PermissionRequest, RequestStatus};
use crate::home::ClaudeHome;
use crate::process::{ClaudeProcess, EventSender, ProcessEvent, Tagged};
use crate::slash::{self, SlashCommand};
use crate::transcript;
pub use titan_engine::session::{CARRY_ON_GOAL, PermissionMode, handoff_command, handoff_goal, handoff_message, handoff_request};

#[derive(Clone, Debug, PartialEq)]
pub enum AgentState {
    Idle,
    Working,
    /// Waiting on the person: what the sidebar exists for.
    Blocked(String),
    Done,
    Error(String),
}

/// How hard the model thinks: Claude Code's `--effort`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effort {
    Low,
    Medium,
    High,
    XHigh,
    Max,
}

impl Effort {
    pub const ALL: [Effort; 5] = [Self::Low, Self::Medium, Self::High, Self::XHigh, Self::Max];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::XHigh => "xhigh",
            Self::Max => "max",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::XHigh => "Extra high",
            Self::Max => "Max",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.as_str() == s)
    }
}

/// The model aliases `--model` accepts, each the newest of its family.
pub const MODEL_ALIASES: [&str; 4] = ["fable", "opus", "sonnet", "haiku"];

#[derive(Clone, Debug, PartialEq)]
pub enum PermissionAnswer {
    Allow,
    /// Allow, and apply Claude Code's own suggestion so it isn't asked again.
    AllowAlways,
    Deny,
    /// AskUserQuestion answered: each question's text to the label picked
    /// (labels joined with ", "), or the person's own words.
    Answers(Map<String, Value>),
}

/// A message waiting for the running turn to end.
#[derive(Clone, Debug)]
pub struct QueuedMessage {
    pub id: u64,
    pub text: String,
    pub attachments: Vec<Attachment>,
    /// Its name in titan-agentd, which keeps the queue when the session
    /// runs there.
    pub item: String,
}

/// Where Claude runs: the app's own child, or titan-agentd's.
enum Backend {
    Child(ClaudeProcess),
    /// `running` false: closed or exited; its last words may still arrive.
    Daemon { id: Id, client: Arc<DaemonClient>, running: bool },
}

/// Where a fork branches off: a conversation, up to a reply.
#[derive(Clone, Debug, PartialEq)]
pub struct ForkPoint {
    pub conversation_id: String,
    pub message_id: Option<String>,
}

impl ForkPoint {
    pub fn arguments(&self) -> Vec<String> {
        let mut args = vec!["--resume".into(), self.conversation_id.clone(), "--fork-session".into()];
        if let Some(m) = &self.message_id {
            args.extend(["--resume-session-at".into(), m.clone()]);
        }
        args
    }
}

/// What the host should act on: things a session can't do by itself.
#[derive(Clone, Debug, PartialEq)]
pub enum SessionEvent {
    /// Claude waits on the person (a prompt).
    Waiting(String),
    /// A turn the person started ended.
    TurnEnded { failure: Option<String>, took: Duration },
    /// `/handoff`: open a new session in the same folder with this message.
    Handoff(String),
    /// `/fork` or Fork from here: open a branch with this note in its composer.
    Fork(ForkPoint, String),
}

/// An MCP server as Claude reported it when the session started: its name,
/// how it connected ("connected", "failed", "needs-auth", "pending"), and the
/// tools it gave the session.
#[derive(Clone, Debug, PartialEq)]
pub struct McpServer {
    pub name: String,
    pub status: String,
    pub tools: Vec<String>,
}

/// The servers from Claude's `init` message, each with its tools: those named
/// `mcp__<name>__…`, where the name has every character other than a letter,
/// a digit, `_` or `-` turned into `_` (as Claude Code names them).
pub fn mcp_servers(init: &Value) -> Vec<McpServer> {
    let tools: Vec<&str> = init["tools"].as_array().map(|t| t.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    init["mcp_servers"]
        .as_array()
        .map(|servers| {
            servers
                .iter()
                .filter_map(|v| {
                    let name = v["name"].as_str()?;
                    let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect();
                    let prefix = format!("mcp__{safe}__");
                    Some(McpServer {
                        name: name.to_string(),
                        status: v["status"].as_str().unwrap_or("unknown").to_string(),
                        tools: tools.iter().filter_map(|t| t.strip_prefix(&prefix)).map(String::from).collect(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub struct AgentSession {
    pub cwd: Option<PathBuf>,
    pub home: ClaudeHome,
    /// Claude's id when resuming a past conversation.
    pub resume_id: Option<String>,
    pub items: Vec<FeedItem>,
    /// Bumped on every change to `items` or `streaming`.
    pub version: u64,
    /// The reply arriving, before its complete message lands.
    pub streaming: String,
    pub state: AgentState,
    pub compacting: bool,
    /// What Claude Code runs in the background, by task id (empty where it
    /// gave none), as it last said; None until it says.
    pub background_tasks: Option<Vec<String>>,
    /// An agent is among them, not only commands.
    background_agent: bool,
    /// Claude works in a turn nobody's message began, as it does when a
    /// background agent hands its answer back.
    own_turn: bool,
    pub model: Option<String>,
    pub claude_session_id: Option<String>,
    pub cost_usd: f64,
    pub context_used: Option<i64>,
    pub context_window: Option<i64>,
    /// `rate_limit_info` as Claude last reported it.
    pub rate_limit: Option<Value>,
    /// The same, read: what the usage ring draws.
    pub rate_limits: Option<crate::rate_limits::RateLimits>,
    pub exit_status: Option<i32>,
    pub title: Option<String>,
    /// The running turn's start, for its ticking time.
    pub turn_started_at: Option<Instant>,
    /// What Claude is doing, in a word or two.
    pub activity: String,
    pub queued: Vec<QueuedMessage>,
    pub permission_mode: PermissionMode,
    pub commands: Vec<SlashCommand>,
    /// The MCP servers Claude reported as the session started.
    pub mcp_servers: Vec<McpServer>,
    /// Waiting for the folder to be trusted; deliberately not spawned.
    pub needs_trust: bool,
    pub history_loading: bool,
    /// Chosen in Titan; None leaves it to settings.json.
    pub model_choice: Option<String>,
    pub effort_choice: Option<Effort>,
    pub default_model: Option<String>,
    /// What outside content it has read, once it has (`taint.rs`): from
    /// then on, what sends something out asks the person, Full mode too.
    pub tainted: Option<String>,
    pub default_effort: Option<Effort>,
    /// Picked during a turn: applied (one restart) when it ends.
    pub pending_model: Option<String>,
    pub pending_effort: Option<Effort>,
    /// `claude` to run: a path (a test's stand-in, `claude-path`), else found.
    pub executable: Option<PathBuf>,
    /// Appended to Claude's system prompt (a full pane), or Titan's whole
    /// system prompt after its lean one (a lean pane).
    pub system_prompt: String,
    /// Started full or lean (`profile.rs`). A lean pane's tools come in
    /// `extra_args`, from whoever starts it.
    pub profile: crate::PaneProfile,
    /// Whether a lean pane's first message needs every tool (`profile.rs`).
    pub needs_full: fn(&str) -> bool,
    /// A system prompt of Titan's in place of Claude Code's (a lean pane's,
    /// a Space agent's), with `system_prompt` after it; none keeps Claude
    /// Code's and adds `system_prompt` at its end.
    pub base_prompt: Option<String>,
    /// Extra environment for the child (TITAN_PANE and the like).
    pub env: HashMap<String, String>,
    /// More of Claude's arguments: Titan's MCP server (`--mcp-config`),
    /// tools allowed or taken away.
    pub extra_args: Vec<String>,
    /// Browser calls that may act ask the person each time, in every mode
    /// (`chrome.rs`): Benji's sessions.
    pub guards_browser: bool,
    /// Kept beside the feed, which a cleared conversation empties while its
    /// Chrome stays open (`acted_in_browser`).
    browser_acted: bool,
    /// A lean pane as it would be full, for when it needs every tool
    /// (`go_full`); none once full, or when nobody said.
    pub full_launch: Option<FullLaunch>,
    /// Run Claude inside this (a Space's sandbox, `srt`) instead of as is.
    pub wrap: Option<crate::sandbox::Launch>,
    /// Why Claude may not start here (a Space's sandbox it can't run in):
    /// said in the feed, and nothing starts.
    pub refused: Option<String>,
    /// Run Claude in titan-agentd, so it outlives the app. None: as the
    /// app's own child.
    pub daemon: Option<Arc<DaemonClient>>,
    /// Another agent than Claude, run over ACP by `titan-mcp --acp-bridge`
    /// in claude's place (`acp.rs`); None for Claude.
    pub acp: Option<crate::acp::AcpAgent>,
    /// That agent's models, by id and name, once it runs.
    pub acp_models: Vec<(String, String)>,

    active_resume_id: Option<String>,
    pending_fork: Option<ForkPoint>,
    /// A copy being compacted in the background (`compact_ahead`), and then
    /// made, until the session moves onto it.
    pub compacting_ahead: bool,
    compacted_copy: Option<compact_ahead::Copy>,
    /// The conversation the copy was made from.
    compact_parent: Option<String>,
    /// Bumped to forget a copy still being made.
    compact_run: u64,
    moving_over: bool,
    compact_jobs: Vec<CompactJob>,
    /// The share of the window to compact ahead at: `compact-ahead`, unless set here.
    pub compact_ahead_share: Option<f64>,
    backend: Option<Backend>,
    /// The daemon replays what happened before this app attached: the
    /// feed is rebuilt, but nothing in it is news.
    replaying: bool,
    reattaching: bool,
    /// The turn running in the daemon when attached, Unix seconds.
    running_since: Option<f64>,
    generation: u64,
    /// Titan's tools now, for a session Titan gives them to
    /// (`launch::tools_fingerprint`); and what its process started with.
    pub fingerprint: Option<String>,
    pub launched_with: Option<String>,
    /// Turns that have ended, counted, so one too quick for a once-a-second
    /// look still shows (session triggers).
    pub turns_ended: u64,
    events_tx: EventSender,
    events_rx: Option<UnboundedReceiver<Tagged>>,
    started: bool,
    /// Results still owed: one per message sent, slash commands included;
    /// one Claude folds into the running turn owes none, which its echo
    /// says. Slash commands are never echoed, hence results, not echoes.
    owed: u32,
    claude_turn_open: bool,
    /// Interrupted: the turn ending next is not followed by the queue.
    hold_queue: bool,
    interrupting: bool,
    /// The last turn to end was interrupted.
    interrupted: bool,
    denied_by_user: HashSet<String>,
    /// Rules for actions auto mode blocked and the person allowed.
    allowed_rules: Vec<String>,
    /// For the one reply after an "Allow once".
    once_rules: Vec<String>,
    last_reply_id: Option<String>,
    handoff_from: Option<usize>,
    events: Vec<SessionEvent>,
}

impl AgentSession {
    pub fn new(cwd: Option<PathBuf>, resume_id: Option<String>, home: ClaudeHome) -> Self {
        let settings = home.settings();
        let (tx, rx) = unbounded();
        Self {
            cwd,
            resume_id: resume_id.clone(),
            items: Vec::new(),
            version: 0,
            streaming: String::new(),
            state: AgentState::Idle,
            compacting: false,
            background_tasks: None,
            background_agent: false,
            own_turn: false,
            model: None,
            claude_session_id: None,
            cost_usd: 0.,
            context_used: None,
            context_window: None,
            rate_limit: None,
            rate_limits: None,
            exit_status: None,
            title: None,
            turn_started_at: None,
            activity: "Thinking".into(),
            queued: Vec::new(),
            permission_mode: PermissionMode::Auto,
            commands: Vec::new(),
            mcp_servers: Vec::new(),
            needs_trust: false,
            history_loading: false,
            model_choice: None,
            effort_choice: None,
            default_model: settings.get("model").and_then(Value::as_str).map(String::from),
            tainted: None,
            default_effort: settings.get("effortLevel").and_then(Value::as_str).and_then(Effort::parse),
            pending_model: None,
            pending_effort: None,
            executable: None,
            system_prompt: titan_prompt(),
            profile: crate::PaneProfile::Full,
            needs_full: crate::profile::needs_full,
            base_prompt: None,
            env: HashMap::new(),
            extra_args: Vec::new(),
            guards_browser: false,
            browser_acted: false,
            full_launch: None,
            wrap: None,
            refused: None,
            daemon: None,
            acp: None,
            acp_models: Vec::new(),
            active_resume_id: resume_id,
            pending_fork: None,
            compacting_ahead: false,
            compacted_copy: None,
            compact_parent: None,
            compact_run: 0,
            moving_over: false,
            compact_jobs: Vec::new(),
            compact_ahead_share: None,
            home,
            backend: None,
            replaying: false,
            reattaching: false,
            running_since: None,
            generation: 0,
            fingerprint: None,
            launched_with: None,
            turns_ended: 0,
            events_tx: tx,
            events_rx: Some(rx),
            started: false,
            owed: 0,
            claude_turn_open: false,
            hold_queue: false,
            interrupting: false,
            interrupted: false,
            denied_by_user: HashSet::new(),
            allowed_rules: Vec::new(),
            once_rules: Vec::new(),
            last_reply_id: None,
            handoff_from: None,
            events: Vec::new(),
        }
    }

    /// A branch of `fork`'s conversation: its history up to where it
    /// branches, and every start branches again until Claude reports the
    /// new conversation (resuming the parent would write into it).
    pub fn forked(cwd: Option<PathBuf>, home: ClaudeHome, fork: ForkPoint) -> Self {
        let mut session = Self::new(cwd, Some(fork.conversation_id.clone()), home);
        session.active_resume_id = None;
        session.pending_fork = Some(fork);
        session
    }

    /// Output of the processes this session starts, to hand to `receive`.
    /// Taken once, by whoever drives the session.
    pub fn take_receiver(&mut self) -> Option<UnboundedReceiver<Tagged>> {
        self.events_rx.take()
    }

    /// What the host should act on since it last asked.
    pub fn take_events(&mut self) -> Vec<SessionEvent> {
        std::mem::take(&mut self.events)
    }

    // MARK: - Reading the state

    /// From a message going in until the last result it is owed.
    pub fn in_turn(&self) -> bool {
        self.owed > 0
    }

    /// Reading again what was said while Titan was closed, not hearing it
    /// live (a session kept by titan-agentd, until it has caught up).
    pub fn catching_up(&self) -> bool {
        self.reattaching || self.replaying
    }

    /// Stopped by the person, and not at work since: nothing should set it
    /// going again on its own.
    pub fn was_interrupted(&self) -> bool {
        self.interrupted && !self.in_turn()
    }

    /// Running a process started with other tools than Titan has now
    /// (`launch::tools_fingerprint`): one titan-agentd kept from before an
    /// update. Unknown (a session from before this was kept) counts.
    pub fn out_of_date(&self) -> bool {
        self.is_alive() && self.fingerprint.is_some() && self.launched_with != self.fingerprint
    }

    /// A lean pane becomes full: Claude Code's own prompt and tools and the
    /// account's MCP servers, on the same conversation (a running process
    /// is replaced). False when it has nothing to become.
    pub fn go_full(&mut self) -> bool {
        self.switch_full("Claude restarted with every tool; the conversation carries on.", false)
    }

    /// `go_full`, saying `notice` whether or not a process was replaced.
    /// `fresh`: nothing was said yet, so there is no conversation to resume
    /// (a waiting process's id has no transcript behind it).
    fn switch_full(&mut self, notice: &str, fresh: bool) -> bool {
        let Some(full) = self.full_launch.take() else { return false };
        if fresh {
            self.active_resume_id = None;
            self.claude_session_id = None;
        }
        self.profile = crate::PaneProfile::Full;
        self.extra_args = full.extra_args;
        self.base_prompt = full.base_prompt;
        self.system_prompt = full.system_prompt;
        let running = self.is_alive();
        self.restart(notice);
        if !running {
            self.notice(notice);
        }
        true
    }

    /// Replace the process with one on Titan's current tools, continuing
    /// the same conversation (the Restart note).
    pub fn restart_for_tools(&mut self) {
        self.restart("Claude restarted with Titan's current tools; the conversation carries on.");
    }

    pub fn is_alive(&self) -> bool {
        match &self.backend {
            Some(Backend::Child(_)) => true,
            Some(Backend::Daemon { running, .. }) => *running,
            None => false,
        }
    }

    /// The process in titan-agentd, while it runs there: what to save so
    /// the next launch can attach to it again.
    pub fn daemon_id(&self) -> Option<Id> {
        match &self.backend {
            Some(Backend::Daemon { id, running: true, .. }) => Some(*id),
            _ => None,
        }
    }

    /// The process's id, for keep-awake and the like.
    pub fn runs_in_daemon(&self) -> bool {
        self.daemon_id().is_some()
    }

    /// The folder Claude is in now, when its commands moved it (`cd`)
    /// from the session's own: none while it is still there.
    pub fn moved_to(&self) -> Option<PathBuf> {
        let cwd = self.cwd.as_ref()?;
        let id = self.conversation_id().map(String::from).or_else(|| self.claude_session_id.clone())?;
        let now = transcript::last_cwd(&transcript::find(&id, cwd, &self.home)?)?;
        let same = |a: &std::path::Path, b: &std::path::Path| a == b || std::fs::canonicalize(a).ok().zip(std::fs::canonicalize(b).ok()).is_some_and(|(a, b)| a == b);
        (!same(&now, cwd) && now.is_dir()).then_some(now)
    }

    /// The conversation a restart resumes.
    pub fn conversation_id(&self) -> Option<&str> {
        self.active_resume_id.as_deref()
    }

    pub fn display_model(&self) -> Option<&str> {
        self.model.as_deref().or(self.model_choice.as_deref()).or(self.default_model.as_deref())
    }

    pub fn effort(&self) -> Option<Effort> {
        self.effort_choice.or(self.default_effort)
    }

    /// The prompt Claude waits on: the oldest unanswered.
    pub fn pending_request(&self) -> Option<&PermissionRequest> {
        self.items.iter().find_map(|i| match &i.kind {
            ItemKind::PermissionRequest(r) if r.status == RequestStatus::Pending => Some(r),
            _ => None,
        })
    }

    pub fn display_name(&self) -> String {
        self.title.clone().unwrap_or_else(|| "claude".into())
    }

    /// Earlier prompts, newest first: this session's, then Claude Code's
    /// `history.jsonl` for the folder. No repeats.
    pub fn prompt_history(&self, limit: usize) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let own = self.items.iter().rev().filter_map(|i| match &i.kind {
            ItemKind::User(t) => Some(t.clone()),
            _ => None,
        });
        let saved = self.cwd.as_ref().map(|c| transcript::prompt_history(c, &self.home)).unwrap_or_default();
        for text in own.chain(saved) {
            let t = text.trim().to_string();
            if !t.is_empty() && out.len() < limit && seen.insert(t.clone()) {
                out.push(t);
            }
        }
        out
    }

    // MARK: - Items

    fn push(&mut self, item: FeedItem) {
        let outside = match &item.kind {
            ItemKind::Tool { name, .. } if crate::taint::reads_outside(name) => Some(name.clone()),
            _ => None,
        };
        self.items.push(item);
        self.version += 1;
        if let Some(tool) = outside {
            self.taint(&format!("{tool}'s result"));
        }
    }

    /// It has read outside content (`what`): said once, kept until /clear.
    pub fn taint(&mut self, what: &str) {
        if self.tainted.is_some() {
            return;
        }
        self.tainted = Some(what.to_string());
        self.notice(format!(
            "This conversation has read outside content ({what}): from now on, anything that sends something out (a push, a post, a message) asks you first."
        ));
    }

    fn changed(&mut self, index: usize) {
        self.items[index].rev += 1;
        self.version += 1;
    }

    fn set_streaming(&mut self, text: String) {
        if self.streaming != text {
            self.streaming = text;
            self.version += 1;
        }
    }

    /// A line of Titan's in the feed.
    pub fn notice(&mut self, text: impl Into<String>) {
        self.push(FeedItem::notice(text));
    }

    /// stderr and failures. Claude says at every start which of the
    /// organisation's MCP servers policy blocks; nothing to act on.
    fn note(&mut self, text: &str) {
        let kept: Vec<&str> = text.lines().filter(|l| !l.contains("MCP server blocked by enterprise policy")).collect();
        let trimmed = kept.join("\n").trim().to_string();
        if !trimmed.is_empty() {
            self.notice(trimmed);
        }
    }

    // MARK: - Lifecycle

    /// With `spawn_now` false the conversation is shown but Claude starts
    /// with the first message: a restored session costs nothing until used.
    pub fn start(&mut self, spawn_now: bool) {
        self.started = true;
        // Nothing can start: say why now, not after a trust question.
        if self.refused.is_some() {
            self.spawn();
            return;
        }
        // Starting untrusted would silently ignore every permission rule
        // (Claude's own; another agent has its own).
        if let Some(cwd) = self.cwd.clone()
            && self.acp.is_none()
            && !self.home.is_trusted(&cwd)
        {
            self.needs_trust = true;
            self.state = AgentState::Blocked("folder not trusted".into());
            self.push(FeedItem::new(ItemKind::TrustRequest(cwd.to_string_lossy().into_owned())));
            return;
        }
        self.replay_transcript();
        if spawn_now {
            self.spawn();
        }
    }

    /// Record the trust flag as Claude Code's dialog does, then start.
    pub fn trust_and_start(&mut self) {
        let Some(cwd) = self.cwd.clone() else { return };
        if let Err(e) = self.home.trust(&cwd) {
            self.note(&format!("could not update {}: {e}", self.home.config_file().display()));
            return;
        }
        self.needs_trust = false;
        self.items.retain(|i| !matches!(i.kind, ItemKind::TrustRequest(_)));
        self.version += 1;
        self.state = AgentState::Idle;
        self.replay_transcript();
        self.spawn();
    }

    /// Show the conversation being resumed, read on a thread of its own:
    /// the pane opens at once and the history arrives when ready.
    fn replay_transcript(&mut self) {
        self.replay_transcript_before(None);
    }

    /// `before`: only what was written before then (Unix seconds); the
    /// daemon's log has the rest.
    fn replay_transcript_before(&mut self, before: Option<f64>) {
        // What Titan said meanwhile goes after it.
        if self.history_loading || self.items.iter().any(|i| !matches!(i.kind, ItemKind::Notice(_))) {
            return;
        }
        let (Some(id), Some(cwd)) = (self.resume_id.clone(), self.cwd.clone()) else { return };
        let Some(path) = transcript::find(&id, &cwd, &self.home) else { return };
        self.history_loading = true;
        let through = self.pending_fork.as_ref().and_then(|f| f.message_id.clone());
        let tx = self.events_tx.clone();
        std::thread::spawn(move || {
            let items = feed::with_previews(transcript::replay_until(&path, 400, through.as_deref(), before), Some(&cwd));
            let context = if through.is_none() { transcript::last_context_tokens(&path) } else { None };
            let _ = tx.unbounded_send(Tagged { generation: 0, event: ProcessEvent::History(items, context) });
        });
    }

    /// Shows what was said before (whether it's the person's, and its text),
    /// kept by whoever starts it: another agent has no transcript of Claude's.
    pub fn show_said(&mut self, earlier: Vec<(bool, String)>) {
        let said = |(mine, text)| FeedItem::new(if mine { ItemKind::User(text) } else { ItemKind::Assistant(text) });
        self.show_history(earlier.into_iter().map(said).collect(), None);
    }

    fn show_history(&mut self, past: Vec<FeedItem>, context: Option<i64>) {
        self.history_loading = false;
        self.context_used = context;
        if past.is_empty() {
            return;
        }
        let carried = if self.pending_fork.is_some() {
            format!("Forked — {} earlier messages carried over", past.len())
        } else {
            format!("Resumed — {} earlier messages", past.len())
        };
        if self.title.is_none() {
            self.title = transcript::title_of(&past);
        }
        // What an earlier process ran in the background ended with it.
        self.background_tasks.get_or_insert_default();
        let now = std::mem::take(&mut self.items);
        self.items = past;
        feed::adopt_answers(&mut self.items, 0);
        self.items.push(FeedItem::notice(carried));
        self.items.extend(now);
        self.version += 1;
    }

    fn spawn(&mut self) {
        if let Some(reason) = self.refused.clone() {
            if !self.items.iter().any(|i| matches!(&i.kind, ItemKind::Notice(t) if *t == reason)) {
                self.notice(reason.clone());
            }
            self.state = AgentState::Error(reason);
            return;
        }
        if let Some(agent) = self.acp {
            self.spawn_acp(agent);
            return;
        }
        let Some(executable) = self.executable.clone().or_else(|| executable::find("claude", None)) else {
            if !self.items.iter().any(|i| matches!(&i.kind, ItemKind::Notice(t) if t == executable::NOT_FOUND)) {
                self.notice(executable::NOT_FOUND);
            }
            self.state = AgentState::Error("Claude Code not found".into());
            return;
        };
        let mut args: Vec<String> = [
            "-p",
            "--output-format",
            "stream-json",
            "--input-format",
            "stream-json",
            "--verbose",
            // Without this the feed only moves once a whole turn completes.
            "--include-partial-messages",
            "--permission-mode",
            self.permission_mode.flag(),
            // Prompts come as `can_use_tool` control requests instead of
            // being denied outright. Needs the initialize below.
            "--permission-prompt-tool",
            "stdio",
            // Each message is echoed as Claude takes it in; see `owed`.
            "--replay-user-messages",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        args.extend(self.prompt_arguments());
        // Blocked actions the person allowed stay allowed in a new process,
        // in the same settings layer as the runtime update.
        // And the taint hook (`taint.rs`), for a pane of Titan's with its helper.
        let hooks = self.env.contains_key("TITAN_PANE").then(crate::control::helper).flatten().map(|h| crate::taint::hook_settings(&h));
        if !self.allowed_rules.is_empty() || self.guards_browser || hooks.is_some() {
            let mut settings = self.permission_settings(&self.allowed_rules);
            if let Some(hooks) = hooks {
                settings["hooks"] = hooks;
            }
            args.extend(["--settings".into(), settings.to_string()]);
        }
        if let Some(fork) = &self.pending_fork {
            args.extend(fork.arguments());
        } else if let Some(id) = &self.active_resume_id {
            args.extend(["--resume".into(), id.clone()]);
        }
        // Print mode ignores settings.json's model: pass it.
        if let Some(model) = self.model_choice.clone().or(self.default_model.clone()) {
            args.extend(["--model".into(), model]);
        }
        if let Some(effort) = self.effort() {
            args.extend(["--effort".into(), effort.as_str().into()]);
        }
        args.extend(self.extra_args.iter().cloned());

        let mut env: HashMap<String, String> = std::env::vars().collect();
        env.insert("TERM_PROGRAM".into(), "TitanGPUI".into());
        env.extend(self.env.clone());
        self.home.apply(&mut env);
        let path = executable::environment_path(&executable, env.get("PATH").map(String::as_str));
        env.insert("PATH".into(), path);
        // In a sandbox: srt runs claude, with the sandbox's own environment.
        let (executable, args) = match &self.wrap {
            Some(wrap) => {
                for key in &wrap.removed {
                    env.remove(key);
                }
                env.extend(wrap.environment.clone());
                (wrap.executable.clone(), wrap.prefix.iter().cloned().chain(args).collect())
            }
            None => (executable, args),
        };
        self.launch(executable, args, env, "claude");
    }

    /// Who the session is with: Claude, or the agent in its place.
    pub fn agent_name(&self) -> &'static str {
        self.acp.map_or("Claude", |a| a.name())
    }

    /// The mode another agent runs in. Where browsers are guarded, none in
    /// which it answers for itself: it asks, and `allows_itself` decides.
    fn acp_mode(&self) -> PermissionMode {
        match self.permission_mode {
            PermissionMode::Auto | PermissionMode::Full if self.guards_browser => PermissionMode::AcceptEdits,
            mode => mode,
        }
    }

    /// Another agent, over ACP: titan-mcp's bridge in claude's place,
    /// speaking stream-json to Titan as claude would (`acp.rs`).
    fn spawn_acp(&mut self, agent: crate::acp::AcpAgent) {
        let said = |s: &mut Self, text: String, state: &str| {
            if !s.items.iter().any(|i| matches!(&i.kind, ItemKind::Notice(t) if *t == text)) {
                s.notice(text);
            }
            s.state = AgentState::Error(state.into());
        };
        let Some(helper) = crate::control::helper() else {
            return said(self, format!("Titan can't find titan-mcp, which runs {}.", agent.name()), "titan-mcp not found");
        };
        // A stand-in for scripted checks, else the installed one.
        let stand_in = std::env::var_os("TITAN_GPUI_ACP_COMMAND").map(PathBuf::from);
        let Some(command) = stand_in.or_else(|| agent.executable()) else {
            let text = format!("{} isn't installed, or Titan can't find `{}`. {}", agent.name(), agent.command(), agent.install());
            return said(self, text, &format!("{} not found", agent.name()));
        };
        // Claude's aliases (opus, settings.json's model) mean nothing to it.
        let model = self.model_choice.clone().filter(|m| !crate::acp::is_claude_model(m));
        // Titan's tools and words, as Claude's arguments say them.
        let given = crate::acp::Given {
            mcp_config: self.extra_args.iter().skip_while(|a| *a != "--mcp-config").nth(1).cloned(),
            prompt: Some(self.system_prompt.clone()),
        };
        let mut args = crate::acp::bridge_arguments(
            agent,
            &command.to_string_lossy(),
            self.active_resume_id.as_deref(),
            model.as_deref(),
            self.effort().map(|e| e.as_str()),
            self.acp_mode().flag(),
            &given,
        );
        // Its own record is all there is of a conversation nothing shows of.
        if !self.items.iter().any(|i| matches!(i.kind, ItemKind::Assistant(_))) {
            args.push("--history".into());
        }
        let mut env: HashMap<String, String> = std::env::vars().collect();
        env.insert("TERM_PROGRAM".into(), "TitanGPUI".into());
        env.extend(self.env.clone());
        // A node script finds node beside it; the login shell's PATH for the rest.
        let path = executable::environment_path(&command, env.get("PATH").map(String::as_str));
        env.insert("PATH".into(), path);
        self.launch(helper, args, env, agent.command());
    }

    /// Start `executable`, in titan-agentd when there is one, and say hello
    /// as the SDK does.
    fn launch(&mut self, executable: PathBuf, args: Vec<String>, env: HashMap<String, String>, what: &str) {
        self.generation += 1;
        self.launched_with = self.fingerprint.clone();
        // In titan-agentd when there is one, so the work goes on after the
        // app quits; as the app's own child otherwise.
        if let Some(client) = self.daemon.clone().filter(|c| c.is_available()) {
            let id = Id::random();
            client.register(id, self.events_tx.clone(), self.generation);
            let spawn = wire::Spawn {
                id,
                executable: executable.to_string_lossy().into_owned(),
                arguments: args.clone(),
                cwd: self.cwd.as_ref().filter(|c| c.is_dir()).map(|c| c.to_string_lossy().into_owned()),
                env: env.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            };
            if client.send(Message::Spawn(spawn)) {
                self.backend = Some(Backend::Daemon { id, client, running: true });
                self.exit_status = None;
                self.write(json!({"type": "control_request", "request_id": "titan-init", "request": {"subtype": "initialize"}}));
                return;
            }
            client.unregister(id);
        }
        match ClaudeProcess::spawn(&executable, &args, &env, self.cwd.as_deref(), self.generation, self.events_tx.clone()) {
            Ok(process) => {
                self.backend = Some(Backend::Child(process));
                self.exit_status = None;
                // The SDK handshake: without it Claude assumes nobody is
                // there to answer, and denies anything that would prompt.
                self.write(json!({"type": "control_request", "request_id": "titan-init", "request": {"subtype": "initialize"}}));
            }
            Err(e) => {
                self.note(&format!("could not start {what}: {e}"));
                self.state = AgentState::Error(format!("could not start {what}"));
            }
        }
    }

    /// Claude's system prompt: Titan's words after Claude Code's own, or
    /// after a prompt of Titan's in place of Claude Code's (`base_prompt`).
    pub fn prompt_arguments(&self) -> [String; 2] {
        match &self.base_prompt {
            None => ["--append-system-prompt".into(), self.system_prompt.clone()],
            Some(base) => ["--system-prompt".into(), format!("{base} {}", self.system_prompt)],
        }
    }

    fn write(&mut self, value: Value) {
        let written = match &self.backend {
            Some(Backend::Child(p)) => p.write(&value),
            Some(Backend::Daemon { id, client, running: true }) => {
                let mut line = serde_json::to_vec(&value).unwrap_or_default();
                line.push(b'\n');
                client.send(Message::Input { id: *id, data: line })
            }
            _ => return,
        };
        if !written {
            self.note("could not write to claude");
        }
    }

    /// End the process. The feed stays.
    pub fn close(&mut self) {
        self.cancel_pending(None);
        match self.backend.take() {
            Some(Backend::Child(mut p)) => p.terminate(),
            Some(Backend::Daemon { id, client, running: true }) => {
                // Its exit still arrives (same generation), for exit_status.
                client.send(Message::Close { id });
            }
            _ => {}
        }
    }

    /// Let go of the process without ending it, as quitting the app does: a
    /// session in titan-agentd keeps working, and the next launch attaches
    /// to it again. One that is the app's own child ends.
    pub fn detach(&mut self) {
        match self.backend.take() {
            Some(Backend::Daemon { id, client, .. }) => client.unregister(id),
            Some(Backend::Child(mut p)) => p.terminate(),
            None => {}
        }
    }

    /// Pick up a session titan-agentd kept running while the app was
    /// closed: its conversation up to the process's start from the
    /// transcript, the rest (a reply still arriving, a prompt still
    /// waiting) from the daemon's log, then live. Gone meanwhile: resumed
    /// from the transcript with the first message, as a restored session.
    pub fn reattach(&mut self, id: Id) {
        self.started = true;
        let Some(client) = self.daemon.clone().filter(|c| c.is_available()) else {
            self.start(false);
            return;
        };
        self.generation += 1;
        self.reattaching = true;
        client.register(id, self.events_tx.clone(), self.generation);
        client.send(Message::Attach { id });
        self.backend = Some(Backend::Daemon { id, client, running: true });
    }

    /// `/plugin args`: Claude Code's interactive `/plugin` has no print-mode
    /// form, so Titan runs `claude plugin args` (install, uninstall, list,
    /// marketplace, …) under this session's account and folder and shows
    /// what it said (Swift's `plugin`). Bare `/plugin` lists them. The job
    /// runs off the main thread; `plugin_done` takes its answer.
    pub fn plugin(&mut self, arguments: &str) -> PluginJob {
        let words: Vec<String> = arguments.split_whitespace().map(String::from).collect();
        let command = if words.is_empty() { vec!["list".to_string()] } else { words };
        self.items.push(FeedItem::new(ItemKind::User(format!("/plugin {arguments}").trim().to_string())));
        self.version += 1;
        let mut env: HashMap<String, String> = std::env::vars().collect();
        env.insert("NO_COLOR".into(), "1".into());
        self.home.apply(&mut env);
        let executable = self.executable.clone().or_else(|| executable::find("claude", None));
        if let Some(e) = &executable {
            let path = executable::environment_path(e, env.get("PATH").map(String::as_str));
            env.insert("PATH".into(), path);
        }
        PluginJob { executable, command, env, cwd: self.cwd.clone().filter(|c| c.is_dir()) }
    }

    /// What `claude plugin` said; a change to what loads replaces the
    /// process, whose `initialize` answer brings the new `/` list.
    pub fn plugin_done(&mut self, command: &[String], status: i32, output: &str) {
        if output.is_empty() {
            self.notice(format!("claude plugin {} exited with {status}", command.join(" ")));
        } else {
            self.notice(output.to_string());
        }
        if status == 0 && plugin_changes_what_loads(command) {
            self.restart("Claude restarted to load the plugin change.");
        }
    }

    /// The turn it was in ends with its process.
    fn forget_turn(&mut self) {
        self.owed = 0;
        self.claude_turn_open = false;
        self.own_turn = false;
        self.interrupting = false;
        self.background_tasks = Some(Vec::new());
        self.set_streaming(String::new());
    }

    /// Replace the process to apply a launch flag, continuing the same
    /// conversation. Not started yet: it picks the flag up on start.
    fn restart(&mut self, notice: &str) {
        let was_running = self.is_alive();
        self.close();
        // The old process's results will never arrive (its generation is
        // gone), so what it owed is forgotten with it.
        self.forget_turn();
        self.state = AgentState::Idle;
        if !was_running || self.needs_trust {
            return;
        }
        self.spawn();
        if self.is_alive() {
            self.notice(notice);
        }
    }

    /// Whether it may still change account: nothing said yet, and not a
    /// conversation resumed or forked, which belong to the login they're under.
    pub fn can_switch_home(&self) -> bool {
        self.resume_id.is_none() && !self.items.iter().any(|i| matches!(i.kind, ItemKind::User(_) | ItemKind::Assistant(_)))
    }

    /// Runs as another Claude account (its config folder) before the first
    /// message: Claude starts again under that login, with that account's
    /// default model and effort, and asks to trust the folder if that
    /// account hasn't. False, and nothing changes, once it can't.
    pub fn switch_home(&mut self, home: ClaudeHome) -> bool {
        if !self.can_switch_home() {
            return false;
        }
        if home.root == self.home.root {
            return true;
        }
        self.close();
        self.forget_turn();
        self.state = AgentState::Idle;
        let settings = home.settings();
        self.default_model = settings.get("model").and_then(Value::as_str).map(String::from);
        self.default_effort = settings.get("effortLevel").and_then(Value::as_str).and_then(Effort::parse);
        self.home = home;
        // The other account's trust question, if it was asked, isn't this one's.
        self.needs_trust = false;
        self.items.retain(|i| !matches!(i.kind, ItemKind::TrustRequest(_)));
        self.version += 1;
        self.start(true);
        true
    }

    /// Before a message: a session restored, or whose Claude exited, starts it.
    fn ensure_process(&mut self) -> bool {
        if !self.is_alive() && !self.needs_trust {
            if !self.started {
                self.start(false);
                if self.needs_trust {
                    return false;
                }
            }
            self.spawn();
        }
        self.is_alive()
    }

    fn handle_exit(&mut self, status: i32) {
        self.exit_status = Some(status);
        self.compacting = false;
        self.forget_turn();
        self.cancel_pending(None);
        self.state = if status == 0 { AgentState::Done } else { AgentState::Error(format!("claude exited {status}")) };
        // Gone, whatever ended it: the next message resumes in a new process.
        self.backend = None;
    }

    // MARK: - Model, effort, permission mode

    /// A model as another agent names it to people; Claude's as they are.
    pub fn model_name<'a>(&'a self, id: &'a str) -> &'a str {
        self.acp_models.iter().find(|(known, _)| known == id).map_or(id, |(_, name)| name)
    }

    pub fn set_model(&mut self, alias: &str) {
        if self.in_turn() {
            let current = self.model_choice.clone().or_else(|| alias_of(self.display_model()));
            self.pending_model = (current.as_deref() != Some(alias)).then(|| alias.to_string());
            return;
        }
        self.pending_model = None;
        if self.model_choice.as_deref() == Some(alias) {
            return;
        }
        self.model_choice = Some(alias.to_string());
        self.model = None;
        self.version += 1;
        self.restart(&format!("Switched to {}.", capitalize(self.model_name(alias))));
    }

    pub fn set_effort(&mut self, effort: Effort) {
        if self.in_turn() {
            self.pending_effort = (Some(effort) != self.effort()).then_some(effort);
            return;
        }
        self.pending_effort = None;
        if Some(effort) == self.effort() {
            return;
        }
        self.effort_choice = Some(effort);
        self.version += 1;
        self.restart(&format!("Effort is now {}.", effort.label().to_lowercase()));
    }

    /// At a pause, what was picked during the turn: one restart for both.
    fn apply_pending_choices(&mut self) {
        if (self.pending_model.is_none() && self.pending_effort.is_none())
            || self.in_turn()
            || !self.queued.is_empty()
            || self.pending_request().is_some()
        {
            return;
        }
        let mut said = Vec::new();
        if let Some(alias) = self.pending_model.take()
            && self.model_choice.as_deref() != Some(&alias)
        {
            said.push(format!("Switched to {}", capitalize(self.model_name(&alias))));
            self.model_choice = Some(alias);
            self.model = None;
        }
        if let Some(effort) = self.pending_effort.take()
            && Some(effort) != self.effort()
        {
            self.effort_choice = Some(effort);
            said.push(format!("effort is now {}", effort.label().to_lowercase()));
        }
        if !said.is_empty() {
            let notice = capitalize(&said.join(", ")) + ".";
            self.restart(&notice);
        }
    }

    /// Restart under another mode, continuing the conversation. A turn the
    /// restart cuts short (running, waiting, or stopped at a denial) carries
    /// on by itself: the mode was changed to let it.
    pub fn set_permission_mode(&mut self, mode: PermissionMode) {
        if mode == self.permission_mode {
            return;
        }
        let stopped_at_denial = self.items.iter().any(|i| match &i.kind {
            ItemKind::PermissionDenied { .. } => true,
            ItemKind::AutoBlocked(a) => !a.allowed,
            _ => false,
        });
        let interrupted = self.in_turn() || self.pending_request().is_some() || stopped_at_denial;
        self.permission_mode = mode;
        self.items.retain(|i| match &i.kind {
            ItemKind::PermissionDenied { .. } => false,
            ItemKind::AutoBlocked(a) => a.allowed,
            _ => true,
        });
        self.version += 1;
        let notice = format!("Permission mode is now {}.{}", mode.label(), if interrupted { "" } else { " Ask again to retry." });
        self.restart(&notice);
        if interrupted && self.is_alive() {
            self.send(&carry_on(mode), Vec::new());
        }
    }

    // MARK: - Sending

    /// Return: goes to Claude at once, taken in at the running turn's next
    /// tool step if there is one, else run as a turn of its own after it.
    pub fn send(&mut self, text: &str, attachments: Vec<Attachment>) {
        let trimmed = text.trim();
        if trimmed.is_empty() && attachments.is_empty() {
            return;
        }
        // A lean pane's first message that names a ticket or a service only
        // an MCP server reaches: it starts full. Its Claude may already be
        // up, waiting; with nothing said yet, replacing it loses nothing.
        if self.profile == crate::PaneProfile::Lean
            && self.resume_id.is_none()
            && !self.items.iter().any(|i| matches!(i.kind, ItemKind::User(_)))
            && (self.needs_full)(trimmed)
        {
            self.switch_full("Started with every tool: this asks for a ticket or a service only an MCP server reaches.", true);
        }
        if !self.ensure_process() {
            return;
        }
        let shown = handoff_goal(trimmed).map(|g| handoff_command(&g)).unwrap_or_else(|| trimmed.to_string());
        self.show_turn(shown, attachments.clone());
        self.owed += 1;
        self.write(user_message(trimmed, &attachments));
    }

    /// ⌥Return: after the running turn, as a turn of its own; now if none runs.
    pub fn queue(&mut self, text: &str, attachments: Vec<Attachment>) {
        let trimmed = text.trim();
        if trimmed.is_empty() && attachments.is_empty() {
            return;
        }
        if !self.in_turn() {
            self.send(trimmed, attachments);
            return;
        }
        let item = format!("q{}", Id::random());
        if let Some(Backend::Daemon { id, client, running: true }) = &self.backend {
            // The daemon keeps it, so it goes in with the app closed too.
            let line = serde_json::to_string(&user_message(trimmed, &attachments)).unwrap_or_default();
            client.send(Message::Enqueue(wire::Queued { id: *id, item: item.clone(), line }));
        }
        self.queued.push(QueuedMessage { id: feed::next_id(), text: trimmed.to_string(), attachments, item });
        self.version += 1;
    }

    /// A queued message, into the running turn now instead.
    pub fn send_queued_now(&mut self, id: u64) {
        if let Some(m) = self.take_queued(id) {
            self.send(&m.text, m.attachments);
        }
    }

    pub fn remove_queued(&mut self, id: u64) {
        self.take_queued(id);
    }

    fn take_queued(&mut self, id: u64) -> Option<QueuedMessage> {
        let index = self.queued.iter().position(|m| m.id == id)?;
        self.version += 1;
        let message = self.queued.remove(index);
        if let Some(Backend::Daemon { id, client, running: true }) = &self.backend {
            client.send(Message::Dequeue { id: *id, item: message.item.clone() });
        }
        Some(message)
    }

    fn send_next_queued(&mut self) {
        let held = std::mem::take(&mut self.hold_queue);
        // The daemon sends its own queue (`Flushed`).
        let daemons = matches!(self.backend, Some(Backend::Daemon { .. }));
        if held || daemons {
            return;
        }
        let Some(next) = (!self.queued.is_empty()).then(|| self.queued.remove(0)) else { return };
        self.send(&next.text, next.attachments);
    }

    fn show_turn(&mut self, text: String, attachments: Vec<Attachment>) {
        if self.title.is_none() && names_conversation(&text) {
            self.title = Some(condense(&text));
        }
        let mut item = FeedItem::new(ItemKind::User(text));
        item.attachments = attachments;
        self.push(item);
        self.state = AgentState::Working;
        // A steering message doesn't restart the turn: its clock and the
        // reply already arriving carry on.
        if !self.in_turn() {
            self.activity = "Thinking".into();
            self.turn_started_at = Some(Instant::now());
            self.set_streaming(String::new());
        }
    }

    /// Stop the running turn as the SDK does, with a control request.
    /// SIGINT would end `claude -p` altogether.
    pub fn interrupt(&mut self) {
        if !self.in_turn() {
            return;
        }
        self.hold_queue = true;
        self.interrupting = true;
        let id = format!("titan-interrupt-{}", feed::next_id());
        self.write(json!({"type": "control_request", "request_id": id, "request": {"subtype": "interrupt"}}));
    }

    // MARK: - Handoff and fork

    /// `/handoff goal`: this session writes the opening message for a fresh
    /// one; its `<handoff>` text goes to the host when the turn ends.
    pub fn handoff(&mut self, goal: &str) {
        let goal = goal.trim();
        self.handoff_from = Some(self.items.len());
        let goal = if goal.is_empty() { CARRY_ON_GOAL } else { goal };
        self.send(&handoff_request(goal), Vec::new());
    }

    fn finish_handoff(&mut self, succeeded: bool) {
        let Some(from) = self.handoff_from.take() else { return };
        let reply = self.items.iter().skip(from).rev().find_map(|i| match &i.kind {
            ItemKind::Assistant(t) => Some(t.clone()),
            _ => None,
        });
        let Some(mut message) = reply.filter(|_| succeeded).and_then(|r| handoff_message(&r)) else {
            self.notice("No handoff: the turn ended without a message for the new session.");
            return;
        };
        if let (Some(id), Some(cwd)) = (self.conversation_id().map(String::from), self.cwd.clone())
            && let Some(path) = transcript::find(&id, &cwd, &self.home)
        {
            message += &format!("\n\nThe earlier session's transcript, for any detail left out: {}", path.display());
        }
        self.notice("Handed off to a new session.");
        self.events.push(SessionEvent::Handoff(message));
    }

    /// A new session with this one's history up to `message_id` (all of it
    /// without one); this one carries on unchanged.
    pub fn fork(&mut self, message_id: Option<String>, note: &str) {
        let has_transcript = match (self.conversation_id(), &self.cwd) {
            (Some(id), Some(cwd)) => transcript::find(id, cwd, &self.home).is_some(),
            _ => false,
        };
        if !has_transcript {
            self.notice("Nothing to fork yet: the conversation has no messages.");
            return;
        }
        self.notice(if message_id.is_none() {
            "Forked into a new session."
        } else {
            "Forked into a new session, from an earlier reply."
        });
        let point = ForkPoint { conversation_id: self.conversation_id().unwrap().to_string(), message_id };
        self.events.push(SessionEvent::Fork(point, note.trim().to_string()));
    }

    // MARK: - Permission prompts

    /// Answer a pending `can_use_tool` request; Claude waits for this.
    pub fn answer(&mut self, request_id: &str, answer: PermissionAnswer) {
        let Some(index) = self.items.iter().rposition(
            |i| matches!(&i.kind, ItemKind::PermissionRequest(r) if r.id == request_id && r.status == RequestStatus::Pending),
        ) else {
            return;
        };
        if let ItemKind::PermissionRequest(r) = &self.items[index].kind {
            self.browser_acted |= answer != PermissionAnswer::Deny && self.acts_in_own_chrome(r);
        }
        let ItemKind::PermissionRequest(request) = &mut self.items[index].kind else { unreachable!() };
        let mut switch_to_edits = false;
        let response = match &answer {
            PermissionAnswer::Allow | PermissionAnswer::AllowAlways => {
                let mut response = json!({"behavior": "allow", "updatedInput": request.input});
                if answer == PermissionAnswer::AllowAlways
                    && let Some(s) = &request.suggestion
                {
                    response["updatedPermissions"] = json!([s.json]);
                    // Claude switches its own mode; keep the footer truthful.
                    switch_to_edits = s.sets_mode.as_deref() == Some("acceptEdits");
                }
                request.status = if answer == PermissionAnswer::Allow { RequestStatus::Allowed } else { RequestStatus::AllowedAlways };
                response
            }
            PermissionAnswer::Answers(answers) => {
                let mut input = request.input.clone();
                input["answers"] = Value::Object(answers.clone());
                request.status = RequestStatus::Allowed;
                request.answers = Some(answers.clone());
                json!({"behavior": "allow", "updatedInput": input})
            }
            PermissionAnswer::Deny => {
                request.status = RequestStatus::Denied;
                if let Some(id) = &request.tool_use_id {
                    self.denied_by_user.insert(id.clone());
                }
                json!({"behavior": "deny", "message": "The user denied this action."})
            }
        };
        if switch_to_edits {
            self.permission_mode = PermissionMode::AcceptEdits;
        }
        self.changed(index);
        self.write(json!({"type": "control_response",
                          "response": {"subtype": "success", "request_id": request_id, "response": response}}));
        if self.pending_request().is_none() {
            self.state = AgentState::Working;
        }
    }

    /// Allow an action auto mode's classifier blocked, and have Claude try
    /// again. Telling Claude "it's fine" doesn't sway the classifier; an
    /// allow rule for exactly the action does. `once`: the rule holds for
    /// the next reply only (the only way a broader rule is allowed).
    pub fn allow_blocked(&mut self, item_id: u64, once: bool) {
        let Some(index) = self.items.iter().position(|i| i.id == item_id) else { return };
        let ItemKind::AutoBlocked(action) = &mut self.items[index].kind else { return };
        if action.allowed || !(once || action.exact_rule) {
            return;
        }
        action.allowed = true;
        let (rule, what) = (action.rule.clone(), action.what.clone());
        if once {
            if !self.once_rules.contains(&rule) {
                self.once_rules.push(rule);
            }
        } else if !self.allowed_rules.contains(&rule) {
            self.allowed_rules.push(rule);
        }
        self.changed(index);
        self.apply_allow_rules();
        self.queue(&format!("{}{what}`. Try it again and carry on.", crate::workers::ALLOWED_RETRY), Vec::new());
    }

    /// The whole list each time: this replaces the layer's permissions.
    fn apply_allow_rules(&mut self) {
        let rules: Vec<String> = self.allowed_rules.iter().chain(&self.once_rules).cloned().collect();
        let id = format!("titan-allow-{}", feed::next_id());
        self.write(json!({"type": "control_request", "request_id": id,
                          "request": {"subtype": "apply_flag_settings", "settings": self.permission_settings(&rules)}}));
    }

    /// The settings layer's permissions: what the person allowed, and what
    /// must ask whatever else is allowed.
    fn permission_settings(&self, allow: &[String]) -> Value {
        let mut permissions = json!({"allow": allow});
        if self.guards_browser {
            permissions["ask"] = json!(crate::chrome::ASK_RULES);
        }
        json!({"permissions": permissions})
    }

    /// What a browser call does, where this session guards them; None: not
    /// a browser's, or not guarded.
    fn browser_weight(&self, tool: &str, input: &Value) -> Option<Weight> {
        self.guards_browser.then(|| crate::chrome::weigh(tool, input)).flatten()
    }

    /// Whether the session answers yes itself: to a browser call that only
    /// looks; never to one that may act; to the rest in YOLO, which asks
    /// nothing, whatever still asks (some MCP tools, hooks), but sending out
    /// after outside content: the taint hook's question is the person's.
    fn allows_itself(&self, tool: &str, input: &Value) -> bool {
        match self.browser_weight(tool, input) {
            Some(Weight::Looks) => true,
            Some(Weight::Opens) => !self.acted_in_browser(),
            Some(Weight::Acts) => false,
            None => self.other_agent_may(tool).unwrap_or_else(|| self.permission_mode == PermissionMode::Full && (self.tainted.is_none() || crate::taint::sends_out(tool, input).is_none())),
        }
    }

    /// Another agent's `tool`: always one Claude is allowed ahead
    /// (`--allowedTools`); where browsers are guarded, never one Titan
    /// doesn't know the reach of (its own browser, its login's MCP servers).
    /// None: as the mode says.
    fn other_agent_may(&self, tool: &str) -> Option<bool> {
        self.acp?;
        if self.guards_browser && !crate::acp::is_known(tool) {
            return Some(false);
        }
        crate::control::tools::read_only().iter().any(|t| t == tool).then_some(true)
    }

    /// Whether the person allowed something in the session's own Chrome: it
    /// may be signed in somewhere since, where opening an address can act.
    fn acted_in_browser(&self) -> bool {
        self.browser_acted || self.items.iter().any(|i| matches!(&i.kind, ItemKind::PermissionRequest(r) if r.status == RequestStatus::Allowed && self.acts_in_own_chrome(r)))
    }

    fn acts_in_own_chrome(&self, request: &PermissionRequest) -> bool {
        crate::chrome::is_isolated(&request.tool) && self.browser_weight(&request.tool, &request.input) == Some(Weight::Acts)
    }

    /// Claude asks to use a tool: answered here, or the person's to answer.
    fn asked(&mut self, mut prompt: PermissionRequest) {
        if self.browser_weight(&prompt.tool, &prompt.input).is_some() {
            // Asked each time: no "always" to offer. And all of its input
            // shows: a field like another tool's can't stand for the rest.
            prompt.suggestion = None;
            prompt.detail = feed::Detail::Other(serde_json::to_string_pretty(&prompt.input).unwrap_or_default());
        }
        let (id, what, tool) = (prompt.id.clone(), prompt.request(), prompt.tool_name.clone());
        let itself = self.allows_itself(&prompt.tool, &prompt.input);
        self.push(FeedItem::new(ItemKind::PermissionRequest(prompt)));
        // Replayed from the daemon's log: answered (or not) at the end of
        // the replay, where its answer would be.
        if itself && !self.replaying {
            return self.answer(&id, PermissionAnswer::Allow);
        }
        self.state = AgentState::Blocked(format!("wants to use {tool}"));
        if !self.replaying {
            self.events.push(SessionEvent::Waiting(format!("{} {what}", self.agent_name())));
        }
    }

    /// Asked while nobody was there: what needs no person, answered now.
    fn answer_what_waited(&mut self) {
        let waiting = self.items.iter().filter_map(|i| match &i.kind {
            ItemKind::PermissionRequest(r) if r.status == RequestStatus::Pending && self.allows_itself(&r.tool, &r.input) => Some(r.id.clone()),
            _ => None,
        });
        for id in waiting.collect::<Vec<_>>() {
            self.answer(&id, PermissionAnswer::Allow);
        }
    }

    /// A request the process can no longer receive an answer to.
    fn cancel_pending(&mut self, request_id: Option<&str>) {
        for i in 0..self.items.len() {
            if let ItemKind::PermissionRequest(r) = &mut self.items[i].kind
                && r.status == RequestStatus::Pending
                && request_id.is_none_or(|id| r.id == id)
            {
                r.status = RequestStatus::Cancelled;
                self.changed(i);
            }
        }
    }

    // MARK: - Reading

    /// One event from a process (or the transcript reader). Events of a
    /// process this session has since replaced are dropped.
    pub fn receive(&mut self, tagged: Tagged) {
        match tagged.event {
            ProcessEvent::History(items, context) => self.show_history(items, context),
            _ if tagged.generation != self.generation => {}
            ProcessEvent::Line(event) => self.handle(event),
            ProcessEvent::Stderr(text) => self.note(&text),
            ProcessEvent::Exited(status) => {
                let was_reattaching = self.reattaching;
                self.reattaching = false;
                self.replaying = false;
                if was_reattaching && self.items.is_empty() {
                    self.replay_transcript();
                }
                self.handle_exit(status);
            }
            ProcessEvent::Spawned { running, started_at, busy_since } => {
                if let Some(Backend::Daemon { running: r, .. }) = &mut self.backend {
                    *r = running;
                }
                if self.reattaching {
                    self.replay_transcript_before(Some(started_at));
                    self.replaying = true;
                    self.running_since = busy_since;
                }
            }
            ProcessEvent::Sent(line) => self.replay_sent(&line),
            ProcessEvent::Queued { item, line } => {
                // Still waiting in the daemon for its turn.
                let said = feed::items_from_message(&line["message"], "user", None);
                let text = said.iter().filter_map(|i| if let ItemKind::User(t) = &i.kind { Some(t.as_str()) } else { None }).collect::<Vec<_>>().join("\n");
                let attachments = said.iter().flat_map(|i| i.attachments.clone()).collect();
                self.queued.push(QueuedMessage { id: feed::next_id(), text, attachments, item });
                self.version += 1;
            }
            ProcessEvent::Flushed(item) => {
                if let Some(index) = self.queued.iter().position(|m| m.item == item) {
                    let message = self.queued.remove(index);
                    self.show_turn(message.text, message.attachments);
                    self.owed += 1;
                }
            }
            ProcessEvent::CaughtUp => {
                if !self.reattaching {
                    return;
                }
                self.reattaching = false;
                self.replaying = false;
                // A turn still running ends with "finished in", timed from
                // when it really started.
                if let Some(since) = self.running_since.take()
                    && self.in_turn()
                {
                    let ago = (unix_now() - since).max(0.);
                    self.turn_started_at = Instant::now().checked_sub(Duration::from_secs_f64(ago)).or(Some(Instant::now()));
                }
                self.answer_what_waited();
                if let Some(waiting) = self.pending_request() {
                    let what = waiting.request();
                    self.state = AgentState::Blocked(format!("wants to use {}", waiting.tool_name));
                    self.events.push(SessionEvent::Waiting(format!("{} {what}", self.agent_name())));
                }
                self.version += 1;
            }
            ProcessEvent::Failed(reason) => {
                self.backend = None;
                if self.reattaching {
                    // Ended while the app was closed (or idle long enough to
                    // be let go): its transcript has it all.
                    self.reattaching = false;
                    self.replaying = false;
                    self.start(false);
                } else {
                    self.note(&format!("could not start claude: {reason}"));
                    self.state = AgentState::Error("could not start claude".into());
                }
            }
        }
    }

    /// A line an earlier app wrote, from the daemon's log: the person's
    /// turns and their answers to prompts.
    fn replay_sent(&mut self, object: &Value) {
        match object["type"].as_str() {
            Some("user") => {
                let said = feed::items_from_message(&object["message"], "user", None);
                if self.title.is_none()
                    && let Some(first) = said.iter().find_map(|i| match &i.kind {
                        ItemKind::User(t) if names_conversation(t) => Some(t.clone()),
                        _ => None,
                    })
                {
                    self.title = Some(condense(&first));
                }
                for item in said {
                    self.push(item);
                }
                self.state = AgentState::Working;
                self.owed += 1;
            }
            Some("control_response") => {
                let response = &object["response"];
                let Some(request_id) = response["request_id"].as_str() else { return };
                let Some(index) = self.items.iter().rposition(|i| matches!(&i.kind, ItemKind::PermissionRequest(r) if r.id == request_id)) else {
                    return;
                };
                let answer = &response["response"];
                let ItemKind::PermissionRequest(request) = &mut self.items[index].kind else { return };
                if answer["behavior"] == "allow" {
                    request.status = if answer["updatedPermissions"].is_null() { RequestStatus::Allowed } else { RequestStatus::AllowedAlways };
                    if let Some(answers) = answer["updatedInput"]["answers"].as_object() {
                        request.answers = Some(answers.clone());
                    }
                } else {
                    request.status = RequestStatus::Denied;
                    if let Some(id) = request.tool_use_id.clone() {
                        self.denied_by_user.insert(id);
                    }
                }
                self.changed(index);
                if self.pending_request().is_none() {
                    self.state = AgentState::Working;
                }
            }
            _ => {}
        }
    }

    fn handle(&mut self, event: Value) {
        match event["type"].as_str() {
            Some("rate_limit_event") => {
                let info = event["rate_limit_info"].clone();
                if let Some(limits) = crate::rate_limits::RateLimits::parse(&info)
                    && self.rate_limits.as_ref() != Some(&limits)
                {
                    // The account's too: its menu shows them in other panes.
                    crate::rate_limits::remember(&self.home.root, &limits);
                    self.rate_limits = Some(limits);
                }
                self.rate_limit = Some(info);
            }
            Some("system") => self.handle_system(&event),
            // What a subagent writes is its own, not the reply arriving here.
            Some("stream_event") if event["parent_tool_use_id"].is_string() => {}
            Some("stream_event") => self.handle_delta(&event["event"]),
            Some("assistant") => {
                let parent = event["parent_tool_use_id"].as_str();
                if parent.is_none() {
                    self.own_turn = true;
                    self.set_streaming(String::new());
                }
                let uuid = event["uuid"].as_str().map(String::from);
                self.append(&event["message"], "assistant", uuid.as_deref(), parent);
                // A subagent's replies run in its own context.
                if parent.is_none() {
                    if uuid.is_some() {
                        self.last_reply_id = uuid;
                    }
                    if let Some(tokens) = feed::context_tokens(&event["message"]["usage"]) {
                        self.context_used = Some(tokens);
                    }
                }
            }
            Some("user") => self.handle_user(&event),
            Some("result") => self.handle_result(&event),
            Some("conversation_reset") => {
                // /clear: a new conversation; a restart must not resume the old one.
                self.drop_compact_ahead();
                if let Some(next) = event["new_conversation_id"].as_str() {
                    self.claude_session_id = Some(next.into());
                    self.active_resume_id = Some(next.into());
                }
                self.items.clear();
                self.background_tasks = Some(Vec::new());
                self.own_turn = false;
                // What it read is gone with the conversation.
                self.tainted = None;
                self.context_used = None;
                self.streaming.clear();
                self.cost_usd = 0.;
                self.state = AgentState::Idle;
                self.push(FeedItem::notice("Conversation cleared"));
            }
            Some("control_request") => {
                let Some(id) = event["request_id"].as_str() else { return };
                let request = &event["request"];
                if request["subtype"] == "can_use_tool"
                    && let Some(prompt) = PermissionRequest::parse(id, request)
                {
                    self.asked(prompt);
                } else {
                    // Nothing else is registered; answer so Claude never waits on us.
                    let id = id.to_string();
                    self.write(json!({"type": "control_response",
                                      "response": {"subtype": "error", "request_id": id, "error": "not supported by Titan"}}));
                }
            }
            Some("control_response") => {
                let response = &event["response"];
                if response["request_id"] == "titan-init"
                    && let Some(found) = slash::parse(&response["response"])
                {
                    self.commands = slash::merged(found);
                    self.version += 1;
                }
            }
            Some("control_cancel_request") => {
                let id = event["request_id"].as_str().map(String::from);
                self.cancel_pending(id.as_deref());
            }
            _ => {}
        }
    }

    /// It runs: which conversation, model and servers it has.
    fn initialized(&mut self, event: &Value) {
        self.model = event["model"].as_str().map(String::from);
        self.claude_session_id = event["session_id"].as_str().map(String::from);
        self.mcp_servers = mcp_servers(event);
        self.acp_models = event["models"].as_array().into_iter().flatten().filter_map(|m| Some((m["id"].as_str()?.into(), m["name"].as_str()?.into()))).collect();
        // A restart continues this conversation, not the one we opened.
        if let Some(live) = self.claude_session_id.clone() {
            self.active_resume_id = Some(live);
            // The fork is made: from here on a conversation of its own.
            self.pending_fork = None;
        }
        self.version += 1;
    }

    fn handle_system(&mut self, event: &Value) {
        match event["subtype"].as_str() {
            Some("init") => self.initialized(event),
            Some("background_tasks_changed") => self.set_background_tasks(&event["tasks"]),
            Some("task_notification") => self.version += feed::end_task_told(&mut self.items, event) as u64,
            // Compacting: a status as it starts and ends, then a boundary.
            Some("status") => {
                if event["status"] == "compacting" {
                    self.compacting = true;
                    self.activity = "Compacting".into();
                    self.state = AgentState::Working;
                } else if let Some(outcome) = event["compact_result"].as_str() {
                    self.compacting = false;
                    if outcome != "success" {
                        self.note(&format!("Compacting the conversation failed ({outcome})"));
                    }
                }
                self.version += 1;
            }
            Some("compact_boundary") => {
                self.compacting = false;
                let metadata = if event["compact_metadata"].is_object() { &event["compact_metadata"] } else { &event["compactMetadata"] };
                if let Some(after) = feed::int(metadata, &["post_tokens", "postTokens"]) {
                    self.context_used = Some(after);
                }
                let notice = feed::compact_notice(metadata);
                self.notice(notice);
            }
            Some("informational") => self.say_informational(event),
            Some(crate::acp::HISTORY) => self.show_said(serde_json::from_value(event["messages"].clone()).unwrap_or_default()),
            _ => {}
        }
    }

    /// Partial messages: text accumulates; the rest lands with the message.
    fn handle_delta(&mut self, event: &Value) {
        if event["type"] == "content_block_start" {
            let block = &event["content_block"];
            self.activity = match block["type"].as_str() {
                Some("thinking" | "redacted_thinking") => "Thinking".into(),
                Some("text") => "Writing".into(),
                Some("tool_use") => activity_for_tool(block["name"].as_str().unwrap_or("")),
                _ => return,
            };
            self.version += 1;
            return;
        }
        if event["type"] == "content_block_delta"
            && event["delta"]["type"] == "text_delta"
            && let Some(text) = event["delta"]["text"].as_str()
        {
            self.streaming.push_str(text);
            self.version += 1;
            self.state = AgentState::Working;
        }
    }

    /// `parent`: the Agent call a subagent's message ran under.
    fn append(&mut self, message: &Value, role: &str, message_id: Option<&str>, parent: Option<&str>) {
        let mut added = feed::items_from_message(message, role, message_id);
        if !added.is_empty() {
            for item in &mut added {
                item.parent = parent.map(String::from);
            }
            let from = self.items.len();
            self.items.extend(added);
            feed::adopt_answers(&mut self.items, from);
            // A page written or opened shows in the feed, below the tool's
            // result; a subagent's stays with it, behind its line.
            if parent.is_none() {
                feed::place_previews(&mut self.items, from, self.cwd.as_deref());
            }
            self.version += 1;
        }
    }

    fn handle_result(&mut self, event: &Value) {
        self.claude_turn_open = false;
        self.own_turn = false;
        self.owed = self.owed.saturating_sub(1);
        // An "Allow once" rule lasts for the reply it was given for.
        if !self.once_rules.is_empty() {
            self.once_rules.clear();
            self.apply_allow_rules();
        }
        if let Some(cost) = event["total_cost_usd"].as_f64() {
            self.cost_usd = cost;
        }
        // Keyed by model id; subagents may add others, so prefer this session's.
        if let Some(usage) = event["modelUsage"].as_object() {
            let entry = self.model.as_ref().and_then(|m| usage.get(m)).or_else(|| usage.values().next());
            if let Some(window) = entry.and_then(|e| e["contextWindow"].as_i64()) {
                self.context_window = Some(window);
            }
        }
        self.set_streaming(String::new());
        self.cancel_pending(None);
        self.note_denials(event["permission_denials"].as_array().cloned().unwrap_or_default());
        self.version += 1;
        // A message sent during it runs next, as part of the same work.
        if self.in_turn() {
            self.state = AgentState::Working;
            return;
        }
        let subtype = event["subtype"].as_str().unwrap_or("success").to_string();
        let mut failure = None;
        self.interrupted = std::mem::take(&mut self.interrupting);
        if self.interrupted {
            // Stopped on purpose: nothing failed and nothing finished.
            self.state = AgentState::Done;
            self.turn_started_at = None;
        } else if subtype != "success" {
            self.state = AgentState::Error(subtype.clone());
            failure = Some(subtype.clone());
        } else {
            self.state = AgentState::Done;
        }
        self.turns_ended += 1;
        if let Some(started) = self.turn_started_at.take() {
            self.events.push(SessionEvent::TurnEnded { failure, took: started.elapsed() });
        }
        if self.state == AgentState::Done && self.handoff_from.is_none() {
            self.compact_ahead_if_due();
        }
        self.finish_handoff(self.state == AgentState::Done && subtype == "success");
        self.send_next_queued();
        self.apply_pending_choices();
        self.move_to_compacted_if_ready();
    }

    /// Its Claude and the environment a claude of its own runs with: its
    /// account's, with a PATH that finds what Claude needs.
    fn claude_and_env(&self) -> Option<(PathBuf, HashMap<String, String>)> {
        let executable = self.executable.clone().or_else(|| executable::find("claude", None))?;
        let mut env: HashMap<String, String> = std::env::vars().collect();
        env.insert("TERM_PROGRAM".into(), "TitanGPUI".into());
        self.home.apply(&mut env);
        let path = executable::environment_path(&executable, env.get("PATH").map(String::as_str));
        env.insert("PATH".into(), path);
        Some((executable, env))
    }

    /// A one-off sorting with this session's Claude and account, for a
    /// command trigger's filter (`triggers::FilterJob`).
    pub fn filter_job(&self) -> Option<crate::triggers::FilterJob> {
        let (executable, env) = self.claude_and_env()?;
        let cwd = self.cwd.clone().unwrap_or_else(std::env::temp_dir);
        Some(crate::triggers::FilterJob { executable, env, cwd })
    }

    // MARK: - Compacting ahead

    /// Past `compact-ahead` percent of the window at the end of a turn:
    /// start a copy compacting while the conversation goes on.
    fn compact_ahead_if_due(&mut self) {
        let share = self.compact_ahead_share.unwrap_or_else(|| crate::config::Settings::load().compact_ahead);
        // The copy is made by a claude of its own, outside any sandbox.
        if share <= 0. || self.wrap.is_some() || self.acp.is_some() || self.compacting_ahead || self.compacted_copy.is_some() || self.compacting || self.pending_fork.is_some() {
            return;
        }
        let (Some(used), Some(window)) = (self.context_used, self.context_window) else { return };
        if window <= 0 || (used as f64) < window as f64 * share / 100. {
            return;
        }
        let (Some(id), Some(cut_at), Some(cwd)) = (self.conversation_id().map(String::from).or_else(|| self.claude_session_id.clone()), self.last_reply_id.clone(), self.cwd.clone()) else {
            return;
        };
        let Some((executable, env)) = self.claude_and_env() else { return };
        self.compacting_ahead = true;
        self.compact_run += 1;
        self.compact_parent = Some(id.clone());
        let model = self.model_choice.clone().or_else(|| self.model.clone());
        self.compact_jobs.push(CompactJob::Make(compact_ahead::MakeJob::new(self.compact_run, executable, &id, &cut_at, model.as_deref(), cwd, env)));
        self.version += 1;
    }

    /// Work for the app to run off the main thread, oldest first.
    pub fn take_compact_job(&mut self) -> Option<CompactJob> {
        (!self.compact_jobs.is_empty()).then(|| self.compact_jobs.remove(0))
    }

    /// A copy made (or not); moved onto at the next pause.
    pub fn compact_made(&mut self, run: u64, copy: Option<compact_ahead::Copy>) {
        if run != self.compact_run {
            return;
        }
        self.compacting_ahead = false;
        self.version += 1;
        let current = self.conversation_id().map(String::from).or_else(|| self.claude_session_id.clone());
        let Some(copy) = copy.filter(|_| current.is_some() && current == self.compact_parent) else { return };
        self.cost_usd += copy.cost_usd;
        self.compacted_copy = Some(copy);
        self.move_to_compacted_if_ready();
    }

    /// Forget a copy: the conversation it was made from is not this one now.
    fn drop_compact_ahead(&mut self) {
        self.compact_run += 1;
        self.compacting_ahead = false;
        self.compacted_copy = None;
    }

    /// At a pause (no turn running or queued, nothing asked), move onto the
    /// compacted copy, with what was said since it was cut appended as it is.
    fn move_to_compacted_if_ready(&mut self) {
        let Some(copy) = self.compacted_copy.clone() else { return };
        if self.moving_over || self.in_turn() || !self.queued.is_empty() || self.pending_request().is_some() {
            return;
        }
        let (Some(id), Some(cwd)) = (self.compact_parent.clone(), self.cwd.clone()) else { return };
        let (Some(parent), Some(target)) = (transcript::find(&id, &cwd, &self.home), transcript::find(&copy.conversation_id, &cwd, &self.home)) else { return };
        self.moving_over = true;
        self.compact_jobs.push(CompactJob::Move(compact_ahead::MoveJob::new(self.compact_run, copy, parent, target, self.last_reply_id.clone())));
    }

    /// The move's outcome. A turn that started meanwhile leaves it for the
    /// next pause.
    pub fn compact_moved(&mut self, job: &compact_ahead::MoveJob, moved: compact_ahead::Moved) {
        self.moving_over = false;
        if self.compacted_copy.as_ref() != Some(&job.copy) {
            return;
        }
        let boundary = match moved {
            compact_ahead::Moved::CutGone => return self.drop_compact_ahead(),
            compact_ahead::Moved::Failed(e) => {
                self.drop_compact_ahead();
                return self.notice(format!("Could not use the conversation compacted in the background: {e}"));
            }
            compact_ahead::Moved::Done { boundary, kept } => (boundary, kept),
        };
        if self.in_turn() || !self.queued.is_empty() || self.pending_request().is_some() || self.last_reply_id != job.mark {
            return;
        }
        let (metadata, kept) = boundary;
        self.compacted_copy = None;
        if let Some(after) = feed::int(&metadata, &["post_tokens", "postTokens"]) {
            self.context_used = Some(after);
        }
        self.active_resume_id = Some(job.copy.conversation_id.clone());
        self.claude_session_id = Some(job.copy.conversation_id.clone());
        let mut notice = feed::compact_notice(&metadata).replace("Conversation compacted", "Compacted in the background");
        if kept > 0 {
            notice += &format!(", the last {kept} message{} kept as they were", if kept == 1 { "" } else { "s" });
        }
        if self.is_alive() {
            self.restart(&notice);
        } else {
            self.notice(notice);
        }
    }

    /// What Claude wasn't allowed to do, reported at the end of a turn;
    /// without it a session just quietly fails to do the work.
    fn note_denials(&mut self, denials: Vec<Value>) {
        let mut names: Vec<String> = Vec::new();
        let mut blocked: Vec<BlockedAction> = Vec::new();
        for denial in &denials {
            let id = denial["tool_use_id"].as_str();
            if id.is_some_and(|id| self.denied_by_user.contains(id)) {
                continue;
            }
            let Some(name) = denial["tool_name"].as_str() else { continue };
            // Auto mode's classifier says so in the tool's result: a card each.
            if let Some(result) = id.and_then(|id| self.tool_result_text(id))
                && let Some(action) = BlockedAction::parse(name, &denial["tool_input"], &result)
            {
                if !blocked.iter().any(|b| b.rule == action.rule) {
                    blocked.push(action);
                }
                continue;
            }
            if !names.iter().any(|n| n == name) {
                names.push(name.to_string());
            }
        }
        if names.is_empty() && blocked.is_empty() {
            return;
        }
        self.state = AgentState::Blocked("needs permission".into());
        for action in blocked {
            self.push(FeedItem::new(ItemKind::AutoBlocked(action)));
        }
        if !names.is_empty() {
            let mode = self.permission_mode;
            self.push(FeedItem::new(ItemKind::PermissionDenied { tools: names, mode }));
        }
    }

    fn tool_result_text(&self, tool_id: &str) -> Option<String> {
        self.items.iter().rev().find_map(|i| match &i.kind {
            ItemKind::ToolResult { tool_id: t, text, .. } if t == tool_id => Some(text.clone()),
            _ => None,
        })
    }
}

impl Drop for AgentSession {
    /// Dropped (its pane went with the window, the app quit): a session in
    /// titan-agentd carries on; the app's own child ends. Closing a pane
    /// ends it on purpose with `close`.
    fn drop(&mut self) {
        self.detach();
    }
}

// MARK: - Helpers

fn titan_prompt() -> String {
    if executable::find_quick("rg").is_some() { format!("{TITAN_PROMPT} {RIPGREP_PROMPT}") } else { TITAN_PROMPT.into() }
}

fn user_message(text: &str, attachments: &[Attachment]) -> Value {
    let mut content = Vec::new();
    for a in attachments {
        if let Attachment::Image { base64, media_type, .. } = a {
            content.push(json!({"type": "image", "source": {"type": "base64", "media_type": media_type, "data": base64}}));
        }
    }
    let paths: Vec<&str> = attachments.iter().filter_map(|a| if let Attachment::File(p) = a { Some(p.as_str()) } else { None }).collect();
    let mut prompt = text.to_string();
    if !paths.is_empty() {
        if !prompt.is_empty() {
            prompt += "\n\n";
        }
        prompt += "Attached files:\n";
        prompt += &paths.iter().map(|p| format!("- {p}")).collect::<Vec<_>>().join("\n");
    }
    if !prompt.is_empty() {
        content.push(json!({"type": "text", "text": prompt}));
    }
    // Long pastes go as blocks of their own, after the prompt.
    for a in attachments {
        if let Attachment::Text(t) = a {
            content.push(json!({"type": "text", "text": t}));
        }
    }
    json!({"type": "user", "message": {"role": "user", "content": content}})
}

fn unix_now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.)
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// The alias a model id belongs to (claude-opus-5-5 is opus).
pub fn alias_of(model: Option<&str>) -> Option<String> {
    let model = model?.to_lowercase();
    MODEL_ALIASES.iter().find(|a| model.contains(*a)).map(|a| a.to_string())
}

/// A tool, as what Claude is doing with it.
pub fn activity_for_tool(name: &str) -> String {
    match name {
        "Bash" | "BashOutput" => "Running a command",
        "Read" | "NotebookRead" => "Reading",
        "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => "Editing",
        "Grep" | "Glob" | "LS" => "Searching",
        "WebFetch" | "WebSearch" => "Searching the web",
        "Task" | "Agent" => "Running an agent",
        "Skill" => "Loading a skill",
        "TodoWrite" => "Planning",
        "" => "Working",
        other => return format!("Using {other}"),
    }
    .into()
}

/// What Titan sends, as the person, to let a turn a mode change cut short
/// carry on. Titan's words, so it never names the conversation.
pub fn carry_on(mode: PermissionMode) -> String {
    format!("Permission mode is now {}. Carry on with what you were doing.", mode.label())
}

fn is_carry_on(text: &str) -> bool {
    text.starts_with("Permission mode is now ") && text.ends_with(". Carry on with what you were doing.")
}

/// Whether a message says what the conversation is about: not a slash or
/// `!` command, nor Titan's own words.
pub fn names_conversation(text: &str) -> bool {
    let t = text.trim();
    // Titan's own words (a worker's report, a worker's task, a Space's
    // brief) don't name the conversation.
    let titans = t.starts_with(crate::workers::REPORT_MARKER) || t.starts_with("[From the Claude session");
    !t.is_empty() && !t.starts_with('/') && !t.starts_with("! ") && !is_carry_on(t) && handoff_goal(t).is_none() && !titans
}

pub fn condense(text: &str) -> String {
    let flat = text.replace('\n', " ");
    if flat.chars().count() > 40 { flat.chars().take(40).collect::<String>() + "…" } else { flat }
}

/// What Claude is told about running in Titan: only what this app does.
pub const TITAN_PROMPT: &str = "You are running inside Titan, a terminal app that shows this conversation as a feed. \
HTML and SVG files you write are displayed to the user inline in the conversation automatically, \
so do not open them in a browser (no `open` command) unless the user asks for that. \
A ```mermaid code block is drawn as a diagram in the feed, so use one when a flow, sequence or \
structure is clearer drawn than described. \
When you finish a task or an investigation, end with a short summary, in simple terms, of what you did and what you found.";

pub const RIPGREP_PROMPT: &str = "To search file contents or list files from the shell, use ripgrep (`rg`, `rg --files`) \
instead of `grep -r` or `find`: it is much faster and skips what .gitignore leaves out.";

/// `claude plugin …`, ready to run off the main thread.
pub struct PluginJob {
    executable: Option<PathBuf>,
    pub command: Vec<String>,
    env: HashMap<String, String>,
    cwd: Option<PathBuf>,
}

impl PluginJob {
    /// Its exit status and what it printed (stdout and stderr together).
    pub fn run(&self) -> (i32, String) {
        let Some(executable) = &self.executable else { return (-1, executable::NOT_FOUND.to_string()) };
        let mut process = std::process::Command::new(executable);
        process.arg("plugin").args(&self.command).env_clear().envs(&self.env).stdin(std::process::Stdio::null());
        if let Some(cwd) = &self.cwd {
            process.current_dir(cwd);
        }
        match process.output() {
            Ok(out) => {
                let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
                text += &String::from_utf8_lossy(&out.stderr);
                (out.status.code().unwrap_or(-1), text.trim().to_string())
            }
            Err(e) => (-1, format!("could not run claude plugin: {e}")),
        }
    }
}

/// Whether these `claude plugin` arguments change what Claude loads, and so
/// are worth replacing the process for. Asking for help or a list isn't.
pub fn plugin_changes_what_loads(command: &[String]) -> bool {
    let Some(first) = command.first() else { return false };
    if command.iter().any(|a| a == "--help" || a == "-h") {
        return false;
    }
    if first == "marketplace" {
        return command.get(1).is_some_and(|c| ["add", "remove", "rm", "update"].contains(&c.as_str()));
    }
    ["install", "i", "uninstall", "remove", "enable", "disable", "update", "prune", "autoremove"].contains(&first.as_str())
}

/// What a lean pane is started with when it goes full (`go_full`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FullLaunch {
    pub extra_args: Vec<String>,
    pub base_prompt: Option<String>,
    pub system_prompt: String,
}
#[cfg(test)]
mod mcp_tests {
    use super::*;

    #[test]
    fn servers_from_init_with_their_tools() {
        let init = json!({
            "type": "system", "subtype": "init",
            "tools": ["Bash", "mcp__notas__read-note", "mcp__notas__list-notes", "mcp__claude_ai_Gmail__search", "mcp__notas2__x"],
            "mcp_servers": [
                {"name": "notas", "status": "connected"},
                {"name": "claude.ai Gmail", "status": "needs-auth"},
                {"name": "broken", "status": "failed"}
            ]
        });
        let servers = mcp_servers(&init);
        assert_eq!(servers.len(), 3);
        assert_eq!(servers[0].tools, vec!["read-note", "list-notes"]);
        assert_eq!(servers[1].status, "needs-auth");
        assert_eq!(servers[1].tools, vec!["search"]);
        assert!(servers[2].tools.is_empty());
        assert!(mcp_servers(&json!({"subtype": "init"})).is_empty());
    }
}

#[cfg(test)]
mod plugin_tests {
    use super::plugin_changes_what_loads as loads;

    #[test]
    fn which_plugin_commands_reload() {
        let v = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
        assert!(loads(&v("install x@y")) && loads(&v("disable x")) && loads(&v("marketplace add a/b")));
        assert!(!loads(&v("list")) && !loads(&v("install --help")) && !loads(&v("marketplace list")) && !loads(&[]));
    }
}

/// Compacting ahead's work, for the app to run off the main thread
/// (`compact_ahead`): make the copy, then move onto it.
pub enum CompactJob {
    Make(compact_ahead::MakeJob),
    Move(compact_ahead::MoveJob),
}

#[cfg(test)]
mod profile_tests {
    use super::*;

    #[test]
    fn another_agent_never_answers_for_itself_where_browsers_are_guarded() {
        let mut s = AgentSession::new(None, None, crate::ClaudeHome::at(std::env::temp_dir().join("titan-acp-guard")));
        s.acp = Some(crate::acp::AcpAgent::Antigravity);
        s.permission_mode = PermissionMode::Full;
        assert_eq!(s.acp_mode(), PermissionMode::Full, "a pane of Titan's: as chosen");
        s.guards_browser = true;
        assert_eq!(s.acp_mode(), PermissionMode::AcceptEdits);
        let allows = |s: &AgentSession, tool: &str| s.allows_itself(tool, &json!({}));
        for tool in ["Bash", "WebFetch", "mcp__titan__terminal_run", "mcp__chrome-devtools__take_snapshot"] {
            assert!(allows(&s, tool), "{tool} goes on in YOLO");
        }
        for tool in ["mcp__chrome-devtools__click", "mcp__gmail__send", "browser_subagent", "Open a page"] {
            assert!(!allows(&s, tool), "{tool} is asked about, YOLO or not");
        }
        s.permission_mode = PermissionMode::Ask;
        assert!(allows(&s, "mcp__titan__terminal_read") && !allows(&s, "Bash") && !allows(&s, "mcp__titan__terminal_run"));
        // Claude's own names go as before.
        s.acp = None;
        s.permission_mode = PermissionMode::Full;
        assert!(allows(&s, "mcp__notas__read-note"));
    }

    #[test]
    fn what_was_said_before_is_shown() {
        let mut s = AgentSession::new(None, None, crate::ClaudeHome::at(std::env::temp_dir().join("titan-acp-said")));
        s.show_said(Vec::new());
        assert!(s.items.is_empty());
        s.show_said(vec![(true, "hi".into()), (false, "hello".into())]);
        assert!(matches!((&s.items[0].kind, &s.items[1].kind), (ItemKind::User(a), ItemKind::Assistant(b)) if a == "hi" && b == "hello"));
        assert!(!s.in_turn());
    }

    #[test]
    fn claude_codes_own_notices_show_once_and_its_status_lines_dont() {
        let mut session = AgentSession::new(None, None, crate::ClaudeHome::at(std::env::temp_dir().join("titan-informational")));
        let notices = |s: &AgentSession| s.items.iter().filter_map(|i| if let ItemKind::Notice(t) = &i.kind { Some(t.clone()) } else { None }).collect::<Vec<_>>();
        let said = |text: &str, level: &str| json!({"type": "system", "subtype": "informational", "content": text, "level": level});
        session.handle(said("The rule Bash(npm test) couldn't be saved.", "warning"));
        session.handle(said("Status: idle", "info"));
        session.handle(said("", "notice"));
        session.handle(said("The rule Bash(npm test) couldn't be saved.", "warning"));
        session.handle(said("This session is on auto, which now autocompacts near 400k tokens.", "notice"));
        assert_eq!(
            notices(&session),
            ["Claude Code: The rule Bash(npm test) couldn't be saved.", "Claude Code: This session is on auto, which now autocompacts near 400k tokens."]
        );
    }

    #[test]
    fn a_lean_pane_replaces_the_system_prompt() {
        let home = ClaudeHome { root: std::env::temp_dir(), config_dir_override: None };
        let mut session = AgentSession::new(None, None, home);
        session.system_prompt = "Titan's words.".into();
        let [flag, prompt] = session.prompt_arguments();
        assert_eq!((flag.as_str(), prompt.as_str()), ("--append-system-prompt", "Titan's words."));
        session.base_prompt = Some(crate::profile::LEAN_PROMPT.into());
        let [flag, prompt] = session.prompt_arguments();
        assert_eq!(flag, "--system-prompt");
        assert!(prompt.starts_with(crate::profile::LEAN_PROMPT) && prompt.ends_with("Titan's words."));
    }
}
