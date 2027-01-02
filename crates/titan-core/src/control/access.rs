//! Which panes `titan do`'s callers may use, and what they did (Swift's
//! `RemoteAccess`).
//!
//! With `remote-control = true`, a caller that is a coding agent (a Claude
//! pane, `claude`, `pi` or `codex` in a shell, or any process running under
//! one; `peer::AGENT_NAMES`) may type into (send_text), read (read_pane) or
//! otherwise act on (pane=) only:
//!  - its own pane, where that makes sense: reading the shell its `claude`
//!    runs in, not typing into its own input;
//!  - the panes it opened, with new_split or a recipe;
//!  - the panes the person granted ("Let Agents Use This Pane"), or let it
//!    only read ("Let Agents Read This Pane": read_pane, nothing else).
//!
//! When an agent types into or reads a shell it may not, Titan asks the
//! person in that pane's window: allow it once, grant the pane, or deny; no
//! answer within [`ASK_TIMEOUT`] is a denial. Anyone else, the person's own
//! shell or a script, may use every pane, and so may everyone with
//! `remote-control = all`.
//!
//! This keeps an agent that was talked into it from typing into a shell
//! with sudo still warm, an ssh session or another Claude, through the tools
//! it is given. It is not a sandbox: whatever runs as this user can always
//! forge its way past a check that runs as this user.

use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime};

use super::peer::SocketPeer;
use super::wire::{Request, pull_request_arguments};
use crate::actions;
use crate::config::RemoteControlMode;

/// How long Titan waits for the person before taking it as a no.
pub const ASK_TIMEOUT: Duration = Duration::from_secs(60);
/// The most log entries kept, until Titan quits.
pub const LOG_LIMIT: usize = 200;

/// Why a caller may use a pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Right {
    /// Not an agent, or `remote-control = all`.
    Anyone,
    /// The caller's own pane.
    Own,
    /// A pane the caller opened.
    Opened,
    /// A pane the person let agents use.
    Granted,
    /// A pane the person let agents read, and nothing more.
    Read,
}

impl Right {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Anyone => "anyone",
            Self::Own => "own",
            Self::Opened => "opened",
            Self::Granted => "granted",
            Self::Read => "read",
        }
    }
}

/// What the person let agents do with a pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grant {
    /// Type into, read and act on it.
    Use,
    /// Only read it (read_pane).
    Read,
}

/// A pane, as the checks need it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    /// What pane= and TITAN_PANE call it.
    pub key: String,
    pub name: String,
    /// shell, claude or browser.
    pub kind: String,
    /// The agent running in a shell: `claude`, `pi`, `codex`.
    pub agent: Option<String>,
}

impl Target {
    pub fn new(key: &str, name: &str, kind: &str, agent: Option<&str>) -> Self {
        Self { key: key.into(), name: name.into(), kind: kind.into(), agent: agent.map(String::from) }
    }

    /// A shell an agent runs in.
    pub fn runs_agent(&self) -> bool {
        self.agent.is_some()
    }

    /// An agent's own: a Claude pane, or a shell an agent runs in.
    pub fn is_agent(&self) -> bool {
        self.kind == "claude" || self.runs_agent()
    }
}

/// Who called.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caller {
    /// What it is known by for the panes it opens: its own pane when that
    /// pane is an agent's, else the agent process it runs under; none when
    /// it can't be told, and then it has only the panes granted.
    pub identity: Option<String>,
    /// A coding agent, which the checks apply to.
    pub agent: bool,
    /// How the log names it.
    pub name: String,
    /// It is Benji's app, by its own process: what it asks for, it asks
    /// for one of its sessions, so it is an agent all the same.
    pub benji: bool,
}

impl Caller {
    /// The person's own code (a Lua plugin, a scripted check).
    pub fn person(name: &str) -> Self {
        Self { identity: None, agent: false, name: name.into(), benji: false }
    }

    /// The caller of `request`: an agent if it says so (CLAUDECODE,
    /// AI_AGENT, the titan_do tool), if it runs under an agent's process,
    /// or if the pane it names is an agent's. A pane named that is not an
    /// agent's is not taken as its own, so TITAN_PANE set to another shell
    /// gains nothing; and an agent found by its process is known by the
    /// pane it was started in (`SocketPeer::agent_panes`), whatever it names.
    pub fn of(request: &Request, pane: Option<&Target>, peer: Option<&SocketPeer>) -> Self {
        let agent_process = peer.and_then(|p| p.agent);
        let agent = request.agent == Some(true) || peer.is_some_and(SocketPeer::is_agent) || pane.is_some_and(Target::is_agent);
        let identity = if pane.is_some_and(Target::is_agent) {
            pane.map(|p| p.key.clone())
        } else {
            agent_process.map(|pid| format!("process:{pid}"))
        };
        let said = pane
            .and_then(|p| p.agent.clone())
            .or_else(|| peer.and_then(|p| p.agent_name.clone()))
            .or_else(|| (pane.is_some_and(|p| p.kind == "claude") || request.agent == Some(true)).then(|| "claude".into()));
        let who = display_name(said.as_deref());
        let benji = agent && peer.is_some_and(SocketPeer::is_benji);
        let name = match (pane, agent_process) {
            _ if benji => "Benji".into(),
            (Some(p), _) if p.kind == "claude" => format!("Claude “{}”", p.name),
            (Some(p), _) if p.runs_agent() => format!("{who} in “{}”", p.name),
            (_, Some(pid)) => format!("{who} outside Titan (pid {pid})"),
            _ if agent => format!("{who} (pane unknown)"),
            (Some(p), _) => format!("shell “{}”", p.name),
            _ => format!("outside Titan{}", peer.filter(|p| p.pid > 0).map(|p| format!(" (pid {})", p.pid)).unwrap_or_default()),
        };
        Self { identity, agent, name, benji }
    }
}

/// How the log names an agent: Claude, Codex, pi.
pub fn display_name(agent: Option<&str>) -> String {
    match agent {
        None | Some("claude") => "Claude",
        Some("codex") => "Codex",
        Some("opencode") => "OpenCode",
        Some("gemini") => "Gemini",
        Some("aider") => "Aider",
        Some("amp") => "Amp",
        Some("goose") => "Goose",
        Some("crush") => "Crush",
        Some("cursor-agent") => "Cursor",
        Some(name) => return name.to_string(),
    }
    .into()
}

/// The action's own name: `send_text` for `send_text:hi`, `Text` or
/// Ghostty's `text`.
pub fn action_name(action: &str) -> String {
    let name = action.split(':').next().unwrap_or(action).to_lowercase();
    actions::alias(&name).to_string()
}

/// Whether a caller may run a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    Allow,
    /// No, and why.
    Refuse(String),
    /// Ask the person; "Grant This Pane" grants the grant. If they deny it
    /// or don't answer, the refusal.
    Ask(Grant, String),
}

/// What Claude is told when running something in a pane it opened (a
/// command for a new pane, or the first text typed into one) is not allowed.
pub const COMMAND_HINT: &str = "Titan asks the user before Claude runs something in a pane it opened (a command for \
a new pane, or the first text typed into one), and it was not allowed (refused, or no answer). \
Ask the user to run it, or to allow it when Titan asks.";

/// What Claude is told when running one of the person's recipes is not allowed.
pub const RECIPE_HINT: &str = "Titan asks the user before Claude runs one of their recipes, and it was not allowed \
(refused, or no answer). Ask the user to run it from Titan's palette.";

/// What Benji's session is told when a Space it asked for is not allowed.
pub const SPACE_HINT: &str = "Titan asks the user before Benji creates a Space, and it was not allowed (refused, or no answer). \
Don't ask again unless the user says to; they can make one themselves with New Space\u{2026} in Titan.";

/// What Claude is told about a pane it may not use.
pub fn grant_hint(pane: &Target) -> String {
    format!(
        "pane {} ({} “{}”) isn't one this conversation may use: it didn't open it, and the user hasn't let agents use it. \
         Ask the user to grant it: in Titan, on that pane, choose “Let Agents Use This Pane” from the command palette. \
         Or open a pane of your own with new_split command=\"...\"; you may type into and read that one.",
        pane.key, pane.kind, pane.name
    )
}

/// What Claude is told about a pane it may only read.
pub fn read_only_hint(pane: &Target, action: &str) -> String {
    format!(
        "pane {} ({} “{}”) is one the user lets agents read, not use: read_pane works there, {action} doesn't. \
         Ask the user to let agents use it: in Titan, on that pane, choose “Let Agents Use This Pane” from the command palette. \
         Or open a pane of your own with new_split command=\"...\"; you may type into and read that one.",
        pane.key, pane.kind, pane.name
    )
}

/// A question for the person: an agent wants to type into or read a pane
/// it may not, run a command in a pane it opened, or run a recipe.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub id: u64,
    /// Who wants it, as the log names it.
    pub caller: String,
    /// send_text, read_pane, new_split, recipe, new_space, or a browser tool.
    pub action: String,
    pub pane: Target,
    /// Where it is, to tell it from panes of the same name: its tab and folder.
    pub place: Option<String>,
    /// What would run or be typed.
    pub text: Option<String>,
    /// What "Grant This Pane" grants.
    pub grant: Grant,
    pub deadline: Instant,
}

impl Ask {
    /// Whether it may be allowed only where all of its text shows: a
    /// Space's goal is what its agent will do.
    pub fn shows_whole(&self) -> bool {
        self.action == "new_space"
    }

    /// Whether "Grant This Pane" grants the pane asked about: a shell's text
    /// can be granted; a command for a new pane (granted once open, by the
    /// server), a recipe or a browser action has no such pane.
    pub fn allows_grant(&self) -> bool {
        !["new_split", "recipe", "new_space"].contains(&self.action.as_str()) && !self.action.starts_with("browser_")
    }
}

/// What the person said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Allow Once: this request, nothing after it.
    Once,
    /// Grant This Pane: the Ask's grant, then this request.
    Grant,
    Deny,
    /// No answer by the deadline: a no.
    Unanswered,
    /// The pane closed before the person answered: a no, at once.
    Closed,
}

impl Answer {
    pub fn allows(self) -> bool {
        matches!(self, Self::Once | Self::Grant)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Once => "once",
            Self::Grant => "grant",
            Self::Deny => "deny",
            Self::Unanswered => "unanswered",
            Self::Closed => "closed",
        }
    }
}

/// One remote request, as the log keeps it.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub time: SystemTime,
    pub caller: String,
    pub action: String,
    /// The pane it acted on, by key and by name.
    pub pane: Option<String>,
    pub pane_name: Option<String>,
    /// Why it failed or was refused; none when it ran.
    pub error: Option<String>,
    /// What the person said, when Titan asked them.
    pub answer: Option<Answer>,
}

/// A pane a remote caller just typed into or read, for its header to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Activity {
    pub typed: bool,
    pub caller: String,
    /// Counts up, so the same thing twice shows twice.
    pub count: u64,
    pub at: Instant,
}

/// The grants, owners, questions and log, until Titan quits.
#[derive(Default)]
pub struct RemoteAccess {
    grants: HashMap<String, Grant>,
    /// Who opened a pane, by the pane's key: the opener's identity. Only
    /// agents' openings are kept; the person's own need no owner.
    owners: HashMap<String, String>,
    /// The questions waiting, oldest first.
    pub asks: Vec<Ask>,
    next_ask: u64,
    pub log: Vec<Entry>,
    pub activity: HashMap<String, Activity>,
}

/// What is the person's own whatever `remote-control` says; None: the
/// other rules decide.
fn persons_own(request: &Request, action: &str, caller: &Caller) -> Option<Decision> {
    // Posted under the person's name, from their editor: never an agent's.
    if caller.agent && pull_request_arguments(action).is_some() {
        return Some(Decision::Refuse(format!(
            "{} posts to the pull request under the user's name, from their editor; agents can't. Suggest the comment to the user instead",
            request.action
        )));
    }
    // Granting is the person's, from Titan itself: no caller does it. Nor
    // does one open the microphone.
    if ["toggle_agent_use", "toggle_agent_read", "show_remote_log", "dictate"].contains(&action) {
        return Some(Decision::Refuse(format!("{action} is the user's own, from Titan's palette or keys; nothing can run it through titan do")));
    }
    // A Space's agent runs without prompts in its sandbox, and its token
    // signs in as the user: the user's to set up, never an agent's.
    // Benji may ask for one, and the person answers each time, with
    // `remote-control = all` too.
    if caller.benji && action == "new_space" {
        return Some(Decision::Ask(Grant::Use, SPACE_HINT.into()));
    }
    if caller.agent && (action == "new_space" || action == "space_token") {
        return Some(Decision::Refuse(format!("{action} is the user's to run: ask them to, from their own shell")));
    }
    None
}

impl RemoteAccess {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn grant_of(&self, pane: &str) -> Option<Grant> {
        self.grants.get(pane).copied()
    }

    pub fn is_granted(&self, pane: &str) -> bool {
        self.grants.contains_key(pane)
    }

    pub fn set_grant(&mut self, pane: &str, grant: Option<Grant>) {
        match grant {
            Some(g) => self.grants.insert(pane.into(), g),
            None => self.grants.remove(pane),
        };
    }

    /// `grant`, or none if the pane has it already.
    pub fn toggle_grant(&mut self, pane: &str, grant: Grant) {
        let now = if self.grant_of(pane) == Some(grant) { None } else { Some(grant) };
        self.set_grant(pane, now);
    }

    /// `caller` opened `pane`.
    pub fn opened(&mut self, pane: &str, caller: &Caller) {
        if let (true, Some(identity)) = (caller.agent, &caller.identity) {
            self.owners.insert(pane.into(), identity.clone());
        }
    }

    /// `pane` belongs to the caller known as `identity` (a worker's panes).
    pub fn set_owner(&mut self, identity: &str, pane: &str) {
        self.owners.insert(pane.into(), identity.into());
    }

    pub fn owner_of(&self, pane: &str) -> Option<&str> {
        self.owners.get(pane).map(String::as_str)
    }

    /// A pane closed: nothing of it is kept.
    pub fn forget(&mut self, pane: &str) {
        self.grants.remove(pane);
        self.owners.remove(pane);
        self.activity.remove(pane);
    }

    /// How `caller` may use `pane`; none: it may not.
    pub fn right(&self, caller: &Caller, pane: &str, mode: RemoteControlMode) -> Option<Right> {
        if mode == RemoteControlMode::All || !caller.agent {
            return Some(Right::Anyone);
        }
        if let Some(identity) = &caller.identity {
            if pane == identity {
                return Some(Right::Own);
            }
            if self.owners.get(pane) == Some(identity) {
                return Some(Right::Opened);
            }
        }
        match self.grants.get(pane) {
            Some(Grant::Use) => Some(Right::Granted),
            Some(Grant::Read) => Some(Right::Read),
            None => None,
        }
    }

    /// Whether `caller` may run `request`. `anchor`: the pane it acts on,
    /// the one pane= names or else the caller's own; none when the request
    /// names none that is here.
    pub fn decision(&self, request: &Request, caller: &Caller, anchor: Option<&Target>, mode: RemoteControlMode) -> Decision {
        let action = action_name(&request.action);
        if let Some(decided) = persons_own(request, &action, caller) {
            return decided;
        }
        if mode == RemoteControlMode::All || !caller.agent {
            return Decision::Allow;
        }
        match action.as_str() {
            "panes" => return Decision::Allow,
            "close_tab" | "close_window" => {
                return Decision::Refuse(format!(
                    "{action} closes every pane in it, and some may not be this conversation's; ask the user to close it, \
                     or close your own panes one at a time with close_pane pane=ID"
                ));
            }
            _ => {}
        }
        // What runs as the person waits for their Allow, once per pane: a
        // command for a new pane (here), the first text typed into a pane
        // the agent opened (below), and a recipe, the person's own commands.
        if action == "new_split" && request.command.is_some() {
            return Decision::Ask(Grant::Use, COMMAND_HINT.into());
        }
        if action == "recipe" {
            return Decision::Ask(Grant::Use, RECIPE_HINT.into());
        }
        let Some(anchor) = anchor else {
            // With no pane, Titan would use the focused one, which is the person's.
            if action == "send_text" || action == "close_pane" {
                return Decision::Refuse(format!(
                    "{action} needs pane=ID, a pane this conversation opened (new_split's result names it) \
                     or one the user lets agents use; titan_panes marks them usable"
                ));
            }
            return Decision::Allow;
        };
        // Typing into or reading a shell is worth asking about; the rest is
        // refused, and so is anything Titan would refuse anyway.
        let askable = anchor.kind == "shell" && (action == "send_text" || action == "read_pane");
        let Some(right) = self.right(caller, &anchor.key, mode) else {
            let hint = grant_hint(anchor);
            return if askable {
                Decision::Ask(if action == "read_pane" { Grant::Read } else { Grant::Use }, hint)
            } else {
                Decision::Refuse(hint)
            };
        };
        if right == Right::Read && action != "read_pane" {
            let hint = read_only_hint(anchor, &action);
            return if askable { Decision::Ask(Grant::Use, hint) } else { Decision::Refuse(hint) };
        }
        if action == "send_text" && right == Right::Own && anchor.runs_agent() {
            return Decision::Refuse(format!(
                "send_text into {} would type into this conversation's own input. To run a command, open a pane for it: \
                 new_split direction=right command=\"...\"; then send_text pane=ID can type there",
                anchor.key
            ));
        }
        // A pane the agent opened is a shell of the person's: the first text
        // it types there waits for the person, and "Allow in This Pane" (a
        // grant) lets it go on typing there without asking.
        if action == "send_text" && right == Right::Opened && self.grants.get(&anchor.key) != Some(&Grant::Use) {
            return Decision::Ask(Grant::Use, COMMAND_HINT.into());
        }
        Decision::Allow
    }

    // MARK: asking the person

    /// Put a question up; the host shows it and calls [`answer`](Self::answer).
    pub fn ask(&mut self, mut ask: Ask) -> u64 {
        self.next_ask += 1;
        ask.id = self.next_ask;
        let id = ask.id;
        self.asks.push(ask);
        id
    }

    /// The person answered (or the deadline passed, or the pane went); a
    /// question already answered stays as it was. The question, if it was
    /// still waiting.
    pub fn answer(&mut self, id: u64, answer: Answer) -> Option<Ask> {
        let index = self.asks.iter().position(|a| a.id == id)?;
        let ask = self.asks.remove(index);
        // Granting read on a pane agents may use already takes nothing away.
        // A command has no pane to grant: "Grant This Pane" is only Allow Once.
        if answer == Answer::Grant && ask.allows_grant() && !(ask.grant == Grant::Read && self.grants.get(&ask.pane.key) == Some(&Grant::Use)) {
            self.grants.insert(ask.pane.key.clone(), ask.grant);
        }
        Some(ask)
    }

    /// The next question the window shows is this one.
    pub fn show_first(&mut self, id: u64) {
        if let Some(index) = self.asks.iter().position(|a| a.id == id) {
            let ask = self.asks.remove(index);
            self.asks.insert(0, ask);
        }
    }

    /// The questions whose deadline has passed.
    pub fn overdue(&self, now: Instant) -> Vec<u64> {
        self.asks.iter().filter(|a| now >= a.deadline).map(|a| a.id).collect()
    }

    // MARK: what callers did

    pub fn record(&mut self, entry: Entry) {
        self.log.push(entry);
        if self.log.len() > LOG_LIMIT {
            let extra = self.log.len() - LOG_LIMIT;
            self.log.drain(..extra);
        }
    }

    pub fn touched(&mut self, pane: &str, typed: bool, caller: &str) {
        let count = self.activity.get(pane).map_or(0, |a| a.count) + 1;
        self.activity.insert(pane.into(), Activity { typed, caller: caller.into(), count, at: Instant::now() });
    }
}

#[cfg(test)]
mod tests {
    //! titan-probe's `accesscheck.swift`, as far as it is about decisions.
    use super::*;

    const R: RemoteControlMode = RemoteControlMode::Restricted;

    fn shell(key: &str) -> Target {
        Target::new(key, "zsh", "shell", None)
    }
    fn claude_pane(key: &str) -> Target {
        Target::new(key, "Fix tests", "claude", None)
    }
    fn req(action: &str, target: Option<&str>) -> Request {
        Request { action: action.into(), target: target.map(String::from), ..Default::default() }
    }
    fn claude(key: &str) -> Caller {
        Caller::of(&Request { agent: Some(true), ..req("panes", None) }, Some(&claude_pane(key)), None)
    }

    #[test]
    fn the_person_may_use_everything() {
        let access = RemoteAccess::new();
        let me = Caller::of(&req("send_text", None), Some(&shell("s1")), None);
        assert!(!me.agent);
        assert_eq!(me.name, "shell “zsh”");
        assert_eq!(access.decision(&req("send_text", Some("s2")), &me, Some(&shell("s2")), R), Decision::Allow);
        assert_eq!(access.right(&me, "s2", R), Some(Right::Anyone));
    }

    #[test]
    fn an_agent_keeps_to_its_panes() {
        let mut access = RemoteAccess::new();
        let me = claude("c1");
        assert!(me.agent);
        assert_eq!(me.identity.as_deref(), Some("c1"));
        assert_eq!(me.name, "Claude “Fix tests”");
        // Another shell: asked about, read or use as the action wants.
        assert!(matches!(access.decision(&req("send_text", Some("s1")), &me, Some(&shell("s1")), R), Decision::Ask(Grant::Use, _)));
        assert!(matches!(access.decision(&req("read_pane", Some("s1")), &me, Some(&shell("s1")), R), Decision::Ask(Grant::Read, _)));
        // Another Claude pane: refused outright.
        assert!(matches!(access.decision(&req("send_text", Some("c2")), &me, Some(&claude_pane("c2")), R), Decision::Refuse(_)));
        // Closing a tab or window: never.
        assert!(matches!(access.decision(&req("close_tab", None), &me, None, R), Decision::Refuse(_)));
        // No pane: send_text would go to the focused one.
        assert!(matches!(access.decision(&req("send_text", None), &me, None, R), Decision::Refuse(_)));
        assert_eq!(access.decision(&req("goto_tab", None), &me, None, R), Decision::Allow);
        assert_eq!(access.decision(&req("panes", None), &me, None, R), Decision::Allow);
        // Everyone, with `all`; pull requests, never.
        assert_eq!(access.decision(&req("send_text", Some("s1")), &me, Some(&shell("s1")), RemoteControlMode::All), Decision::Allow);
        assert!(matches!(access.decision(&req("pr_comment", None), &me, None, RemoteControlMode::All), Decision::Refuse(_)));
        assert!(matches!(access.decision(&req("new_space", None), &me, None, RemoteControlMode::All), Decision::Refuse(_)));
        let person = Caller::person("shell");
        assert!(matches!(access.decision(&req("toggle_agent_use", None), &person, None, R), Decision::Refuse(_)));
        assert!(matches!(access.decision(&req("dictate", None), &person, None, RemoteControlMode::All), Decision::Refuse(_)));

        // A pane it opened: reading is fine, the first text waits for the person.
        access.opened("s3", &me);
        assert_eq!(access.right(&me, "s3", R), Some(Right::Opened));
        assert_eq!(access.decision(&req("read_pane", Some("s3")), &me, Some(&shell("s3")), R), Decision::Allow);
        assert!(matches!(access.decision(&req("send_text", Some("s3")), &me, Some(&shell("s3")), R), Decision::Ask(Grant::Use, _)));
        access.set_grant("s3", Some(Grant::Use));
        assert_eq!(access.decision(&req("send_text", Some("s3")), &me, Some(&shell("s3")), R), Decision::Allow);
        // Another conversation didn't open it.
        assert_eq!(access.right(&claude("c9"), "s3", R), Some(Right::Granted));
        access.set_grant("s3", None);
        assert_eq!(access.right(&claude("c9"), "s3", R), None);

        // A command for a new pane, and a recipe: asked, and not grantable.
        let split = Request { command: Some("npm run dev".into()), ..req("new_split", None) };
        assert!(matches!(access.decision(&split, &me, None, R), Decision::Ask(Grant::Use, _)));
        assert!(matches!(access.decision(&req("recipe", None), &me, None, R), Decision::Ask(_, _)));
        assert_eq!(access.decision(&req("new_split", None), &me, None, R), Decision::Allow);
    }

    #[test]
    fn benji_asks_for_a_space_and_no_other_agent_does() {
        let access = RemoteAccess::new();
        let benji = Caller { identity: None, agent: true, name: "Benji".into(), benji: true };
        for mode in [R, RemoteControlMode::All] {
            assert!(matches!(access.decision(&req("new_space", None), &benji, None, mode), Decision::Ask(_, _)), "{mode:?}");
            assert!(matches!(access.decision(&req("space_token", None), &benji, None, mode), Decision::Refuse(_)), "{mode:?}");
            assert!(matches!(access.decision(&req("new_space", None), &claude("c1"), None, mode), Decision::Refuse(_)), "{mode:?}");
        }
        // Saying so isn't enough: this process isn't Benji's app.
        let peer = SocketPeer { pid: std::process::id() as i32, ..Default::default() };
        assert!(!Caller::of(&Request { agent: Some(true), ..req("new_space", None) }, None, Some(&peer)).benji);
    }

    #[test]
    fn read_grants_read_only() {
        let mut access = RemoteAccess::new();
        let me = claude("c1");
        access.set_grant("s1", Some(Grant::Read));
        assert_eq!(access.decision(&req("read_pane", Some("s1")), &me, Some(&shell("s1")), R), Decision::Allow);
        assert!(matches!(access.decision(&req("send_text", Some("s1")), &me, Some(&shell("s1")), R), Decision::Ask(Grant::Use, _)));
        assert!(matches!(access.decision(&req("close_pane", Some("s1")), &me, Some(&shell("s1")), R), Decision::Refuse(_)));
        access.toggle_grant("s1", Grant::Read);
        assert_eq!(access.grant_of("s1"), None);
    }

    #[test]
    fn an_agent_in_a_shell_cannot_type_into_itself() {
        let access = RemoteAccess::new();
        let pane = Target::new("s1", "zsh", "shell", Some("claude"));
        let me = Caller::of(&req("send_text", Some("s1")), Some(&pane), None);
        assert!(me.agent);
        assert_eq!(me.name, "Claude in “zsh”");
        assert_eq!(access.right(&me, "s1", R), Some(Right::Own));
        assert!(matches!(access.decision(&req("send_text", Some("s1")), &me, Some(&pane), R), Decision::Refuse(m) if m.contains("own input")));
        assert_eq!(access.decision(&req("read_pane", Some("s1")), &me, Some(&pane), R), Decision::Allow);
    }

    #[test]
    fn a_process_found_agent_is_known_by_its_process() {
        let peer = SocketPeer { uid: 501, pid: 900, agent: Some(800), agent_name: Some("codex".into()), agent_panes: vec![] };
        let me = Caller::of(&req("panes", None), None, Some(&peer));
        assert!(me.agent);
        assert_eq!(me.identity.as_deref(), Some("process:800"));
        assert_eq!(me.name, "Codex outside Titan (pid 800)");
        // A shell named as its own is not its own.
        let me = Caller::of(&req("panes", None), Some(&shell("s1")), Some(&peer));
        assert_eq!(me.identity.as_deref(), Some("process:800"));
        // An environment marker alone: no identity, only granted panes.
        let marked = SocketPeer { uid: 501, pid: 900, agent: None, agent_name: Some("pi".into()), agent_panes: vec![] };
        let me = Caller::of(&req("panes", None), None, Some(&marked));
        assert!(me.agent && me.identity.is_none());
        assert_eq!(me.name, "pi (pane unknown)");
    }

    #[test]
    fn answers_grant_what_was_asked() {
        let mut access = RemoteAccess::new();
        let ask = |action: &str, grant| Ask {
            id: 0,
            caller: "Claude".into(),
            action: action.into(),
            pane: shell("s1"),
            place: None,
            text: None,
            grant,
            deadline: Instant::now(),
        };
        let id = access.ask(ask("read_pane", Grant::Read));
        assert_eq!(access.overdue(Instant::now() + Duration::from_secs(1)), vec![id]);
        assert!(access.answer(id, Answer::Grant).is_some());
        assert_eq!(access.grant_of("s1"), Some(Grant::Read));
        assert!(access.answer(id, Answer::Deny).is_none(), "answered once");
        // Read asked on a pane agents may use takes nothing away.
        access.set_grant("s1", Some(Grant::Use));
        let id = access.ask(ask("read_pane", Grant::Read));
        access.answer(id, Answer::Grant);
        assert_eq!(access.grant_of("s1"), Some(Grant::Use));
        // A command has no pane to grant.
        access.set_grant("s1", None);
        let id = access.ask(ask("new_split", Grant::Use));
        access.answer(id, Answer::Grant);
        assert_eq!(access.grant_of("s1"), None);
    }

    #[test]
    fn the_log_keeps_the_latest() {
        let mut access = RemoteAccess::new();
        for i in 0..(LOG_LIMIT + 5) {
            access.record(Entry {
                time: SystemTime::now(),
                caller: "x".into(),
                action: format!("a{i}"),
                pane: None,
                pane_name: None,
                error: None,
                answer: None,
            });
        }
        assert_eq!(access.log.len(), LOG_LIMIT);
        assert_eq!(access.log[0].action, "a5");
    }
}
