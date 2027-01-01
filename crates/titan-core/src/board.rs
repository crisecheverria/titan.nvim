//! A Space's board: every worker of a Space at a glance, sorted by what
//! needs the person first (waiting on them, then stuck, failed, working,
//! not started, done, closed).
//!
//! This is the part that needs no window: what one worker's feed says about
//! it (the tool it is in and since when, the files it wrote, sub-agents
//! running, errors) and what the workers say together (two writing the same
//! file in the same checkout). `spaces_ui.rs` draws it.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::{Duration, SystemTime};

use crate::feed::{FeedItem, ItemKind};
use crate::workers::CardState;

/// Working, but nothing new in the feed for this long: stuck, perhaps.
pub const STUCK_AFTER: Duration = Duration::from_secs(5 * 60);

/// Tools that write a file named by their summary.
const WRITERS: [&str; 4] = ["Write", "Edit", "MultiEdit", "NotebookEdit"];
/// Tools that start a sub-agent.
const SUBAGENTS: [&str; 2] = ["Agent", "Task"];

/// Where a worker sits on the board, in the order shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Lane {
    NeedsYou,
    Stuck,
    Failed,
    Working,
    Idle,
    Done,
    Closed,
}

impl Lane {
    pub const ALL: [Lane; 7] = [Lane::NeedsYou, Lane::Stuck, Lane::Failed, Lane::Working, Lane::Idle, Lane::Done, Lane::Closed];

    pub fn title(self) -> &'static str {
        match self {
            Lane::NeedsYou => "Needs you",
            Lane::Stuck => "Stuck?",
            Lane::Failed => "Failed",
            Lane::Working => "Working",
            Lane::Idle => "Not started",
            Lane::Done => "Done",
            Lane::Closed => "Closed",
        }
    }

    /// A worker's lane: its card's state, and stuck when working with
    /// nothing new for `STUCK_AFTER`. None: its tab closed.
    pub fn of(state: Option<CardState>, quiet: Option<Duration>) -> Lane {
        match state {
            None => Lane::Closed,
            Some(CardState::Waiting) => Lane::NeedsYou,
            Some(CardState::Working) if quiet.is_some_and(|q| q >= STUCK_AFTER) => Lane::Stuck,
            Some(CardState::Working) => Lane::Working,
            Some(CardState::Failed) => Lane::Failed,
            Some(CardState::Idle) => Lane::Idle,
            Some(CardState::Done) => Lane::Done,
        }
    }

    /// Whether a worker in this lane may still write to its checkout.
    pub fn live(self) -> bool {
        matches!(self, Lane::NeedsYou | Lane::Stuck | Lane::Working)
    }
}

/// What a worker's feed says about it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Signals {
    /// The tool it is in now (called, no result yet), by its own name, and
    /// since when.
    pub tool: Option<(String, SystemTime)>,
    /// The newest item in its feed: how long it has been quiet.
    pub last: Option<SystemTime>,
    /// Files it wrote or edited, as named in the calls.
    pub files: BTreeSet<String>,
    /// Sub-agents started and not yet back.
    pub subagents: usize,
    /// Tool calls made, and how many came back as errors.
    pub calls: usize,
    pub errors: usize,
    /// MCP servers it used (`mcp__<server>__<tool>`).
    pub servers: BTreeSet<String>,
    /// Calls by tool, by its own name.
    pub tools: BTreeMap<String, usize>,
    /// Skills it loaded.
    pub skills: BTreeSet<String>,
    /// Every call, oldest first: for the board only (commands and files
    /// are content a view is never told).
    pub actions: Vec<Action>,
    /// Each turn: from the message that started it to the last thing in it.
    pub turns: Vec<(SystemTime, SystemTime)>,
    /// Each wait on the person: from the question to what came next; none
    /// while it still waits.
    pub waits: Vec<(SystemTime, Option<SystemTime>)>,
    /// The merge risk it gave its change, in its latest reply that gives
    /// one.
    pub risk: Option<Risk>,
}

/// A builder's own rating of its change: `Merge risk: high` in a reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Risk {
    Low,
    Medium,
    High,
}

impl Risk {
    pub fn label(self) -> &'static str {
        match self {
            Risk::Low => "low",
            Risk::Medium => "medium",
            Risk::High => "high",
        }
    }

    /// The rating a reply gives, its last if it gives several: "Merge risk"
    /// then low, medium or high, whatever Markdown or punctuation is between
    /// (`**Merge risk:** High`, `Merge risk — medium (set by impact)`).
    pub fn in_text(text: &str) -> Option<Risk> {
        let lower = text.to_lowercase();
        lower.match_indices("merge risk").filter_map(|(at, phrase)| {
            let rest = lower[at + phrase.len()..].trim_start_matches(|c: char| !c.is_alphanumeric() && c != '\n');
            let word: String = rest.chars().take_while(|c| c.is_alphabetic()).collect();
            match word.as_str() {
                "low" => Some(Risk::Low),
                "medium" | "med" | "moderate" => Some(Risk::Medium),
                "high" => Some(Risk::High),
                _ => None,
            }
        })
        .last()
    }
}

/// One tool call, as the board lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    /// The tool's own name (`mcp__github__create_issue`).
    pub name: String,
    /// The tool, as the board says it (`github · create_issue`).
    pub tool: String,
    /// What it did: the command run, the file's name, the pattern, ….
    pub what: String,
    pub at: SystemTime,
    /// When its result came; none while it runs.
    pub ended: Option<SystemTime>,
    pub failed: bool,
    /// Called, and no result yet.
    pub open: bool,
}

impl Signals {
    /// Tools by calls, most first, then by name.
    pub fn top_tools(&self) -> Vec<(&str, usize)> {
        let mut tools: Vec<(&str, usize)> = self.tools.iter().map(|(t, n)| (t.as_str(), *n)).collect();
        tools.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        tools
    }
}

/// What a call did, in a few words: a command as run, a file by its name.
fn what(name: &str, summary: &str, description: Option<&str>) -> String {
    let file = || summary.rsplit('/').next().unwrap_or(summary).to_string();
    match name {
        "Bash" if !summary.is_empty() => summary.to_string(),
        "Read" | "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => file(),
        "Agent" | "Task" => description.unwrap_or(summary).to_string(),
        _ if !summary.is_empty() => summary.to_string(),
        _ => description.unwrap_or("").to_string(),
    }
}

/// How a call came back.
#[derive(Clone, Copy)]
struct Answer {
    failed: bool,
    at: SystemTime,
}

/// Each call's latest result, by the call's id.
fn answers<T: std::borrow::Borrow<FeedItem>>(items: &[T]) -> HashMap<&str, Answer> {
    items
        .iter()
        .map(|i| i.borrow())
        .filter_map(|i| match &i.kind {
            ItemKind::ToolResult { tool_id, is_error, .. } => Some((tool_id.as_str(), Answer { failed: *is_error, at: i.at })),
            _ => None,
        })
        .collect()
}

impl Signals {
    /// From a feed's items, or from some of them (a subagent's own).
    pub fn read<T: std::borrow::Borrow<FeedItem>>(items: &[T]) -> Self {
        let mut signals = Signals::default();
        let answered = answers(items);
        for (n, item) in items.iter().map(|i| i.borrow()).enumerate() {
            match &item.kind {
                ItemKind::User(_) => signals.turns.push((item.at, item.at)),
                ItemKind::Assistant(text) => {
                    if let Some(risk) = Risk::in_text(text) {
                        signals.risk = Some(risk);
                    }
                }
                ItemKind::PermissionRequest(r) => {
                    let end = (r.status != crate::feed::RequestStatus::Pending).then(|| items.get(n + 1).map(|i| i.borrow().at).unwrap_or(item.at));
                    signals.waits.push((item.at, end));
                }
                _ => {}
            }
            if let Some(turn) = signals.turns.last_mut() {
                turn.1 = item.at;
            }
            match &item.kind {
                ItemKind::Tool { id, name, summary } => {
                    signals.calls += 1;
                    let result = answered.get(id.as_str()).copied();
                    let open = result.is_none();
                    *signals.tools.entry(name.clone()).or_default() += 1;
                    if name == "Skill" && !summary.is_empty() {
                        signals.skills.insert(summary.clone());
                    }
                    signals.actions.push(Action {
                        name: name.clone(),
                        ended: result.map(|r| r.at),
                        tool: tool_label(name),
                        what: what(name, summary, item.tool_description.as_deref()),
                        at: item.at,
                        failed: result.is_some_and(|r| r.failed),
                        open,
                    });
                    if WRITERS.contains(&name.as_str()) && !summary.is_empty() {
                        signals.files.insert(summary.clone());
                    }
                    if SUBAGENTS.contains(&name.as_str()) && open {
                        signals.subagents += 1;
                    }
                    if let Some(server) = mcp_server(name) {
                        signals.servers.insert(server.to_string());
                    }
                    if open {
                        signals.tool = Some((name.clone(), item.at));
                    }
                }
                ItemKind::ToolResult { is_error: true, tool_id, .. } if !tool_id.is_empty() => signals.errors += 1,
                _ => {}
            }
        }
        signals.last = items.last().map(|i| i.borrow().at);
        signals
    }

    /// How long nothing new has come in.
    pub fn quiet(&self, now: SystemTime) -> Option<Duration> {
        self.last.and_then(|t| now.duration_since(t).ok())
    }
}

/// A subagent a session started (an Agent call) and all it did, as the
/// session's feed has it: a line in the feed, a tile on a Space's board.
#[derive(Clone, Debug, PartialEq)]
pub struct Subagent {
    /// The Agent call's id.
    pub id: String,
    /// Its kind, as called (`Explore`, `general-purpose`).
    pub kind: String,
    /// What it is for, in the caller's words.
    pub title: String,
    pub started: SystemTime,
    /// Launched in the background: its caller goes on, and its turns may
    /// end, while it works.
    pub background: bool,
    /// Its id among what runs in the background, when its launch said.
    pub task: Option<String>,
    /// When it handed its answer back; none while it runs.
    pub ended: Option<SystemTime>,
    pub failed: bool,
    /// The answer it handed back.
    pub answer: Option<String>,
    /// From its own tool calls.
    pub signals: Signals,
}

/// What of a session still runs.
#[derive(Clone, Copy, Debug, Default)]
pub struct Live<'a> {
    pub in_turn: bool,
    /// The ids of what it runs in the background (empty where Claude Code
    /// gave none); None when it never said.
    pub background: Option<&'a [String]>,
}

impl Live<'_> {
    /// Whether background task `id` runs, as far as can be told.
    pub fn runs(self, id: Option<&str>) -> bool {
        let Some(tasks) = self.background else { return self.in_turn };
        tasks.iter().any(|t| t.is_empty() || id.is_none_or(|id| t == id))
    }

    /// Whether Claude Code names task `id` among what runs: certain, where
    /// `runs` may guess.
    pub fn lists(self, id: Option<&str>) -> bool {
        id.is_some_and(|id| self.background.is_some_and(|tasks| tasks.iter().any(|t| t == id)))
    }
}

/// Where a subagent stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Standing {
    Running,
    Done,
    Failed,
    /// Its caller's turn is over, and it never answered.
    Stopped,
    /// It ran in the background and no longer does, and how it ended was
    /// never heard.
    Ended,
}

impl Standing {
    /// Its name in a check's output.
    pub fn name(self) -> &'static str {
        match self {
            Standing::Running => "working",
            Standing::Done => "done",
            Standing::Failed => "failed",
            Standing::Stopped => "stopped",
            Standing::Ended => "ended",
        }
    }
}

impl Subagent {
    pub fn standing(&self, live: Live) -> Standing {
        let runs = if self.background { live.runs(self.task.as_deref()) } else { live.in_turn };
        match (self.ended, runs) {
            // Ended once, and told to go on.
            _ if self.background && live.lists(self.task.as_deref()) => Standing::Running,
            (Some(_), _) if self.failed => Standing::Failed,
            (Some(_), _) => Standing::Done,
            (None, true) => Standing::Running,
            (None, false) if self.background => Standing::Ended,
            (None, false) => Standing::Stopped,
        }
    }

    /// Its kind as shown (`kind_label`).
    pub fn label(&self) -> String {
        kind_label(&self.kind)
    }

    /// Where it stands, in a few words: the tool it is in, or the first
    /// line of its answer.
    pub fn status(&self, live: Live) -> String {
        let standing = self.standing(live);
        match (&self.answer, &self.signals.tool) {
            (Some(answer), _) if standing != Standing::Running => first_line(answer),
            _ if standing == Standing::Ended => "Its answer wasn't heard".into(),
            (_, Some((tool, _))) => format!("In {}", tool_label(tool)),
            // What it does in the background isn't told here.
            _ if self.background => "Working in the background".into(),
            _ if self.signals.calls == 0 => "Starting".into(),
            _ => "Thinking".into(),
        }
    }

    /// When it ended; none while it runs, for the first time or again.
    pub fn over(&self, live: Live) -> Option<SystemTime> {
        self.ended.filter(|_| self.standing(live) != Standing::Running)
    }
}

/// `general-purpose` is Agent; any other kind as it is.
pub fn kind_label(kind: &str) -> String {
    if kind == "general-purpose" { "Agent".into() } else { kind.to_string() }
}

/// The first line of an answer that says something, without Markdown's
/// marks, cut to a line's length.
pub(crate) fn first_line(text: &str) -> String {
    let line = text.lines().map(|l| l.trim().trim_start_matches(['#', '>', '-', '*', ' ']).replace("**", "").replace('`', "")).find(|l| !l.is_empty()).unwrap_or_default();
    match line.char_indices().nth(140) {
        Some((at, _)) => format!("{}…", &line[..at]),
        None => line,
    }
}

/// Every subagent the feed's session started, oldest first.
pub fn subagents(items: &[FeedItem]) -> Vec<Subagent> {
    let mut own: HashMap<&str, Vec<&FeedItem>> = HashMap::new();
    for item in items {
        if let Some(parent) = &item.parent {
            own.entry(parent.as_str()).or_default().push(item);
        }
    }
    let none = Vec::new();
    items
        .iter()
        .filter_map(|item| match &item.kind {
            ItemKind::Tool { id, .. } => subagent_from(item, own.get(id.as_str()).unwrap_or(&none)),
            _ => None,
        })
        .collect()
}

/// How many subagents run in the background: `Signals` counts only those
/// their caller waits for, as it can't tell whether the others still do.
pub fn in_background(items: &[FeedItem], live: Live) -> usize {
    subagents(items).iter().filter(|a| a.background && a.standing(live) == Standing::Running).count()
}

/// The subagent started by the call `id`, and its own items in order (its
/// task, what it said, its calls and their output, its answer last).
pub fn subagent<'a>(items: &'a [FeedItem], id: &str) -> Option<(Subagent, Vec<&'a FeedItem>)> {
    let call = items.iter().find(|i| matches!(&i.kind, ItemKind::Tool { id: i, .. } if i == id))?;
    let own: Vec<&FeedItem> = items.iter().filter(|i| i.parent.as_deref() == Some(id)).collect();
    let agent = subagent_from(call, &own)?;
    // That it was launched is said to its caller's model, not to a person.
    Some((agent, own.into_iter().filter(|i| launch_of(i, id).is_none()).collect()))
}

/// The result of call `id`, when `item` is one: its text, and whether it
/// failed.
fn result_of<'a>(item: &'a FeedItem, id: &str) -> Option<(&'a str, bool)> {
    match &item.kind {
        ItemKind::ToolResult { tool_id, text, is_error } if tool_id == id => Some((text, *is_error)),
        _ => None,
    }
}

/// The words `item` says call `id` was launched in the background with.
fn launch_of<'a>(item: &'a FeedItem, id: &str) -> Option<&'a str> {
    result_of(item, id).filter(|(text, failed)| !failed && crate::feed::is_launch(text)).map(|(text, _)| text)
}

/// `call`, when it starts a subagent of the session's own, with `own`: the
/// items that ran under it.
fn subagent_from(call: &FeedItem, own: &[&FeedItem]) -> Option<Subagent> {
    let (ItemKind::Tool { id, summary, .. }, Some(kind), None) = (&call.kind, &call.subagent, &call.parent) else { return None };
    let launch = own.iter().find_map(|i| launch_of(i, id));
    // The latest: one told to go on answers again.
    let answer = own.iter().rev().filter(|i| launch_of(i, id).is_none()).find_map(|i| result_of(i, id).map(|(text, failed)| (text.to_string(), failed, i.at)));
    // Its own calls; the answer is the call's, not one of them.
    let calls: Vec<&FeedItem> = own.iter().copied().filter(|i| result_of(i, id).is_none()).collect();
    let mut signals = Signals::read(&calls);
    // Its rating is in its answer; its task only asks for one.
    signals.risk = answer.as_ref().and_then(|a| Risk::in_text(&a.0));
    Some(Subagent {
        id: id.clone(),
        kind: kind.clone(),
        title: call.tool_description.clone().unwrap_or_else(|| summary.lines().next().unwrap_or("").to_string()),
        started: call.at,
        background: launch.is_some(),
        task: launch.and_then(crate::feed::launched_task),
        ended: answer.as_ref().map(|a| a.2),
        failed: answer.as_ref().is_some_and(|a| a.1),
        answer: answer.map(|a| a.0),
        signals,
    })
}

/// `mcp__github__create_issue` → `github`.
pub fn mcp_server(tool: &str) -> Option<&str> {
    let rest = tool.strip_prefix("mcp__")?;
    let (server, _) = rest.split_once("__")?;
    (!server.is_empty()).then_some(server)
}

/// A tool's name as the board says it: an MCP tool as `server · tool`.
pub fn tool_label(tool: &str) -> String {
    match tool.strip_prefix("mcp__").and_then(|r| r.split_once("__")) {
        Some((server, name)) => format!("{server} · {name}"),
        None => tool.to_string(),
    }
}

/// Files written by two or more live workers in the same checkout: for each
/// worker (by index), the files it shares, and with whom.
///
/// `workers` is, per worker: its checkout, its lane and the files it wrote.
/// A worker in a worktree of its own collides with nobody else's.
pub fn collisions(workers: &[(String, Lane, &BTreeSet<String>)]) -> BTreeMap<usize, Vec<(String, Vec<usize>)>> {
    let mut by_file: BTreeMap<(&str, &str), Vec<usize>> = BTreeMap::new();
    for (i, (checkout, lane, files)) in workers.iter().enumerate() {
        if !lane.live() && *lane != Lane::Done {
            continue;
        }
        for file in files.iter() {
            by_file.entry((checkout.as_str(), file.as_str())).or_default().push(i);
        }
    }
    let mut out: BTreeMap<usize, Vec<(String, Vec<usize>)>> = BTreeMap::new();
    for ((_, file), who) in by_file {
        // Two finished workers that wrote the same file did so in turn: only
        // a pair with one still running can still step on each other.
        if who.len() < 2 || !who.iter().any(|i| workers[*i].1.live()) {
            continue;
        }
        for i in &who {
            let others = who.iter().copied().filter(|j| j != i).collect();
            out.entry(*i).or_default().push((file.to_string(), others));
        }
    }
    out
}

/// A span as the board says it: `12s`, `4m`, `1h 5m`.
pub fn span(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m", s / 60),
        _ if s % 3600 / 60 == 0 => format!("{}h", s / 3600),
        _ => format!("{}h {}m", s / 3600, s % 3600 / 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(id: &str, name: &str, summary: &str, at: SystemTime) -> FeedItem {
        let mut item = FeedItem::new(ItemKind::Tool { id: id.into(), name: name.into(), summary: summary.into() });
        item.at = at;
        item
    }

    fn result(id: &str, error: bool, at: SystemTime) -> FeedItem {
        let mut item = FeedItem::new(ItemKind::ToolResult { tool_id: id.into(), text: String::new(), is_error: error });
        item.at = at;
        item
    }

    #[test]
    fn a_subagent_and_what_it_did() {
        let t = |s: u64| SystemTime::UNIX_EPOCH + Duration::from_secs(s);
        let own = |mut item: FeedItem, parent: &str| {
            item.parent = Some(parent.into());
            item
        };
        let mut call = tool("a1", "Agent", "Look into this request", t(1));
        call.subagent = Some("Explore".into());
        call.tool_description = Some("Look into the trim".into());
        let mut task = FeedItem::new(ItemKind::Assistant("Look into this. Give a Merge risk: low, medium or high.".into()));
        task.at = t(2);
        let mut items = vec![call, own(task, "a1"), own(tool("b1", "Read", "/p/a.rs", t(3)), "a1"), own(result("b1", false, t(4)), "a1"), own(tool("b2", "Bash", "ls", t(5)), "a1"), tool("m1", "Read", "/p/main.rs", t(6))];
        let running = subagents(&items);
        assert_eq!(running.len(), 1);
        let s = &running[0];
        assert_eq!((s.label().as_str(), s.title.as_str()), ("Explore", "Look into the trim"));
        // Its own calls only, the one open now; the task's words rate nothing.
        assert_eq!((s.signals.calls, s.ended, s.signals.risk), (2, None, None));
        assert_eq!(s.status(Live { in_turn: true, background: None }), "In Bash");
        // Its answer ends it, and is what it says.
        let mut answer = FeedItem::new(ItemKind::ToolResult { tool_id: "a1".into(), text: "\n**Size: S** — one query\nMerge risk: low".into(), is_error: false });
        answer.at = t(9);
        items.push(own(result("b2", false, t(8)), "a1"));
        items.push(own(answer, "a1"));
        let (done, its) = subagent(&items, "a1").unwrap();
        assert_eq!((done.ended, done.failed, done.signals.risk), (Some(t(9)), false, Some(Risk::Low)));
        assert_eq!(done.status(Live::default()), "Size: S — one query");
        assert_eq!(its.len(), 6);
        assert_eq!(kind_label("general-purpose"), "Agent");
        assert_eq!(kind_label("Explore"), "Explore");
    }

    #[test]
    fn a_launch_is_no_answer() {
        let own = |text: &str, failed: bool| {
            let mut item = FeedItem::new(ItemKind::ToolResult { tool_id: "a1".into(), text: text.into(), is_error: failed });
            item.parent = Some("a1".into());
            item
        };
        let mut call = tool("a1", "Agent", "Look", SystemTime::now());
        call.subagent = Some("Plan".into());
        let mut items = vec![call];
        let standing = |items: &[FeedItem], in_turn, tasks: Option<&[&str]>| {
            let tasks: Option<Vec<String>> = tasks.map(|t| t.iter().map(|t| t.to_string()).collect());
            subagents(items)[0].standing(Live { in_turn, background: tasks.as_deref() })
        };
        // In its caller's turn: with it, and stopped without.
        assert_eq!(standing(&items, true, None), Standing::Running);
        assert_eq!(standing(&items, false, Some(&["t9"])), Standing::Stopped);
        items.push(own("Async agent launched successfully.\nagentId: t1 (internal)", false));
        let (agent, its) = subagent(&items, "a1").unwrap();
        assert_eq!((agent.background, agent.task.as_deref(), agent.ended, agent.answer.as_deref()), (true, Some("t1"), None, None));
        assert_eq!((agent.status(Live { in_turn: true, background: None }).as_str(), its.len()), ("Working in the background", 0));
        assert_eq!(agent.status(Live::default()), "Its answer wasn't heard");
        assert_eq!(standing(&items, false, Some(&["t1"])), Standing::Running);
        assert_eq!(standing(&items, false, Some(&[""])), Standing::Running, "tasks without ids");
        assert_eq!(standing(&items, true, Some(&["t2"])), Standing::Ended, "only others run");
        assert_eq!((standing(&items, true, None), standing(&items, false, None)), (Standing::Running, Standing::Ended));
        // Its end, and a later one; between them it was told to go on.
        items.push(own("Out of tokens", true));
        assert_eq!(standing(&items, false, Some(&["t2", ""])), Standing::Failed);
        let again = ["t1".to_string()];
        let live = Live { in_turn: false, background: Some(&again) };
        let agent = &subagents(&items)[0];
        assert_eq!((agent.standing(live), agent.status(live).as_str(), agent.over(live)), (Standing::Running, "Working in the background", None));
        assert_eq!((in_background(&items, live), in_background(&items, Live::default())), (1, 0));
        items.push(own("Found it.", false));
        assert_eq!(standing(&items, false, Some(&[])), Standing::Done);
        assert_eq!(subagents(&items)[0].status(Live::default()), "Found it.");
        // Waited for until it is back, or launched.
        assert_eq!([Signals::read(&items[..1]).subagents, Signals::read(&items[..2]).subagents, Signals::read(&items).subagents], [1, 0, 0]);
    }

    #[test]
    fn signals_follow_the_feed() {
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1000);
        let at = |s| t0 + Duration::from_secs(s);
        let items = vec![
            tool("a", "Edit", "/repo/src/lib.rs", at(0)),
            result("a", false, at(1)),
            tool("b", "Bash", "cargo test", at(2)),
            result("b", true, at(3)),
            tool("c", "mcp__github__create_issue", "", at(4)),
            result("c", false, at(5)),
            tool("d", "Agent", "look around", at(6)),
            tool("e", "Write", "/repo/notes.md", at(7)),
        ];
        let s = Signals::read(&items);
        assert_eq!(s.calls, 5);
        assert_eq!(s.errors, 1);
        assert_eq!(s.subagents, 1);
        assert_eq!(s.files.iter().cloned().collect::<Vec<_>>(), vec!["/repo/notes.md", "/repo/src/lib.rs"]);
        assert_eq!(s.servers.iter().cloned().collect::<Vec<_>>(), vec!["github"]);
        assert_eq!(s.tool, Some(("Write".into(), at(7))));
        assert_eq!(s.quiet(at(67)), Some(Duration::from_secs(60)));
        assert_eq!(s.top_tools()[0], ("Agent", 1));
        let actions: Vec<(&str, &str, bool)> = s.actions.iter().map(|a| (a.tool.as_str(), a.what.as_str(), a.failed)).collect();
        assert_eq!(actions[0], ("Edit", "lib.rs", false));
        assert_eq!(actions[1], ("Bash", "cargo test", true));
        assert_eq!(actions[2], ("github · create_issue", "", false));
        assert!(s.actions[4].open && !s.actions[0].open);
        assert_eq!((s.actions[0].at, s.actions[0].ended), (at(0), Some(at(1))));
        assert!(s.turns.is_empty() && s.waits.is_empty());
    }

    #[test]
    fn lanes() {
        assert_eq!(Lane::of(None, None), Lane::Closed);
        assert_eq!(Lane::of(Some(CardState::Waiting), Some(Duration::from_secs(9999))), Lane::NeedsYou);
        assert_eq!(Lane::of(Some(CardState::Working), Some(Duration::from_secs(10))), Lane::Working);
        assert_eq!(Lane::of(Some(CardState::Working), Some(STUCK_AFTER)), Lane::Stuck);
        assert_eq!(Lane::of(Some(CardState::Done), None), Lane::Done);
        assert!(Lane::NeedsYou < Lane::Stuck && Lane::Working < Lane::Done);
    }

    #[test]
    fn collisions_need_a_shared_checkout_and_a_live_worker() {
        let shared: BTreeSet<String> = ["src/a.rs".to_string()].into();
        let other: BTreeSet<String> = ["src/b.rs".to_string()].into();
        let workers = vec![
            ("/space".to_string(), Lane::Working, &shared),
            ("/space".to_string(), Lane::Done, &shared),
            ("/own-tree".to_string(), Lane::Working, &shared),
            ("/space".to_string(), Lane::Working, &other),
        ];
        let found = collisions(&workers);
        assert_eq!(found.get(&0), Some(&vec![("src/a.rs".to_string(), vec![1])]));
        assert_eq!(found.get(&1), Some(&vec![("src/a.rs".to_string(), vec![0])]));
        assert!(!found.contains_key(&2) && !found.contains_key(&3));

        let both_done = vec![("/space".to_string(), Lane::Done, &shared), ("/space".to_string(), Lane::Done, &shared)];
        assert!(collisions(&both_done).is_empty());
    }

    #[test]
    fn labels() {
        assert_eq!(mcp_server("mcp__github__create_issue"), Some("github"));
        assert_eq!(mcp_server("Bash"), None);
        assert_eq!(tool_label("mcp__titan__worker_start"), "titan · worker_start");
        assert_eq!(span(Duration::from_secs(42)), "42s");
        assert_eq!(span(Duration::from_secs(301)), "5m");
        assert_eq!(span(Duration::from_secs(3900)), "1h 5m");
        assert_eq!(span(Duration::from_secs(7200)), "2h");
    }

    #[test]
    fn a_reply_gives_its_merge_risk() {
        assert_eq!(Risk::in_text("Done.\n\nMerge risk: high (set by rollback)"), Some(Risk::High));
        assert_eq!(Risk::in_text("**Merge risk:** Medium\n- Impact: medium"), Some(Risk::Medium));
        assert_eq!(Risk::in_text("## Merge risk — low"), Some(Risk::Low));
        // The last rating counts: a builder that lowered its risk says so again.
        assert_eq!(Risk::in_text("Merge risk: high\n…added the log line.\nMerge risk: low"), Some(Risk::Low));
        // Talking about merge risk isn't a rating, nor a heading with nothing after it.
        assert_eq!(Risk::in_text("I'll rate the merge risk once the tests pass."), None);
        assert_eq!(Risk::in_text("Merge risk:\n- Alignment: low"), None);
        assert_eq!(Risk::in_text("Built it."), None);
    }

    #[test]
    fn the_latest_rating_is_the_workers() {
        let reply = |text: &str| FeedItem::new(ItemKind::Assistant(text.into()));
        let items = vec![reply("Merge risk: high"), reply("Fixed the gap."), reply("Merge risk: medium")];
        assert_eq!(Signals::read(&items).risk, Some(Risk::Medium));
        // A later reply without one keeps the last rating.
        let items = vec![reply("Merge risk: low"), reply("Anything else?")];
        assert_eq!(Signals::read(&items).risk, Some(Risk::Low));
        assert_eq!(Signals::read(&[reply("hi")]).risk, None);
    }
}
