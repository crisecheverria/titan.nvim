//! Scheduled and watching workers for titand's sessions, as Titan GPUI
//! has them: worker_schedule (a timer), worker_listen (files changing),
//! worker_watch_command (a command's new output), worker_watch_pane (a
//! pane's output in Rex, or its commands failing) and worker_watch_session
//! (another session's turn ending). Each tells its session a message,
//! which it takes in when its turn allows. What counts, when a trigger
//! fires and what it says are titan-core's (`triggers`, `workers`).
//!
//! Rex panes are read with `rex capture` every few seconds, off the main
//! loop: their new lines are matched against the patterns watching them.
//! A command failing is seen from the pane's last exit changing.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant, SystemTime};

use ::notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use titan_core::triggers::{self, Changes, On, TurnFacts, TurnWatch};
use titan_core::workers::{self, Schedule};
use titan_core::{AgentState, redaction};

use crate::host::Host;

/// A trigger, by its session's key and its id.
pub type Key = (String, String);

/// How often timers are looked at.
const TIMER_CHECK: Duration = Duration::from_secs(30);
/// How often watched Rex panes are read.
const PANE_POLL: Duration = Duration::from_secs(2);
/// A session in a turn makes its own changes and output: what happens
/// this soon after one doesn't count.
const BUSY: Duration = Duration::from_secs(3);
/// The lines of a pane kept to find where the next capture's new ones start.
const PANE_TAIL: usize = 50;

/// What a command trigger's filter sorted: kept lines, or why it couldn't
/// (and every line); how many were sorted; how many more weren't shown.
type Sorted = (Key, Result<Vec<String>, (String, Vec<String>)>, usize, usize);

/// A command trigger's run: its output, or why it failed.
type Ran = (Key, Result<String, String>);

/// A pane read: its id, what it shows and how its last command ended.
type PaneRead = (String, Result<(String, Option<String>), String>);

pub struct Engine {
    changes: HashMap<Key, Changes>,
    patterns: HashMap<Key, regex::Regex>,
    turns: HashMap<Key, TurnWatch>,
    last_busy: HashMap<String, Instant>,
    last_timers: Instant,
    watches: Watches,
    /// Command triggers running now, and their outputs coming back.
    running: HashSet<Key>,
    ran: (Sender<Ran>, Receiver<Ran>),
    sorted: (Sender<Sorted>, Receiver<Sorted>),
    /// Rex panes: the end of what each showed, and its last exit as Rex said it.
    pane_tail: HashMap<String, Vec<String>>,
    pane_exit: HashMap<String, Option<String>>,
    pane_failures: Vec<(String, String)>,
    pane_reading: Option<Receiver<Vec<PaneRead>>>,
    last_pane_poll: Instant,
}

impl Default for Engine {
    fn default() -> Self {
        Self {
            changes: HashMap::new(),
            patterns: HashMap::new(),
            turns: HashMap::new(),
            last_busy: HashMap::new(),
            last_timers: Instant::now(),
            watches: Watches::default(),
            running: HashSet::new(),
            ran: channel(),
            sorted: channel(),
            pane_tail: HashMap::new(),
            pane_exit: HashMap::new(),
            pane_failures: Vec::new(),
            pane_reading: None,
            last_pane_poll: Instant::now() - PANE_POLL,
        }
    }
}

/// What a session looks like, for a session trigger.
pub(crate) fn turn_facts(s: &titan_core::session::AgentSession) -> TurnFacts {
    TurnFacts {
        in_turn: s.in_turn(),
        request_id: s.pending_request().map(|r| r.id.clone()),
        request_tool: s.pending_request().map(|r| r.tool_name.clone()),
        needs_trust: s.needs_trust,
        failed: matches!(s.state, AgentState::Error(_)),
        catching_up: s.history_loading,
        turns_ended: s.turns_ended,
    }
}

impl Host {
    /// Hands `text` to session `key` (taken in when its turn allows);
    /// `quietly`: the turn it starts ends with no notification.
    pub(crate) fn deliver(&mut self, key: &str, text: &str, quietly: bool) {
        if let Some(h) = self.hosted(key) {
            if quietly && !h.session.in_turn() {
                h.quiet = true;
            }
            h.session.queue(text, Vec::new());
        }
    }

    fn schedule(&mut self, key: &Key) -> Option<&mut Schedule> {
        self.hosted(&key.0)?.schedules.iter_mut().find(|s| s.id == key.1)
    }

    fn all_triggers(&self) -> Vec<(Key, On)> {
        self.sessions.iter().flat_map(|h| h.schedules.iter().map(move |s| ((h.key.clone(), s.id.clone()), s.on.clone()))).collect()
    }

    /// Ends a trigger, telling its session `text` when given.
    fn end_trigger(&mut self, key: &Key, text: Option<String>) {
        if let Some(h) = self.hosted(&key.0) {
            h.schedules.retain(|s| s.id != key.1);
        }
        self.triggers.turns.remove(key);
        self.triggers.changes.remove(key);
        if let Some(text) = text {
            self.deliver(&key.0, &text, false);
        }
    }

    /// The triggers' side of a tick.
    pub(crate) fn run_triggers(&mut self) {
        let wall = SystemTime::now();
        let now = Instant::now();
        for h in &mut self.sessions {
            h.schedules.retain(|s| !s.expired(wall));
        }
        let all = self.all_triggers();
        let live: HashSet<&Key> = all.iter().map(|(k, _)| k).collect();
        let t = &mut self.triggers;
        t.changes.retain(|k, _| live.contains(k));
        t.patterns.retain(|k, _| live.contains(k));
        t.turns.retain(|k, _| live.contains(k));
        t.watches.sync(all.iter().filter_map(|(k, on)| match on {
            On::FileChanged { root, glob } => Some((k.clone(), root.clone(), glob.clone())),
            _ => None,
        }));
        for h in &self.sessions {
            if h.session.in_turn() {
                self.triggers.last_busy.insert(h.key.clone(), now);
            }
        }
        let busy = |t: &Engine, key: &str| t.last_busy.get(key).is_some_and(|at| now.duration_since(*at) < BUSY);
        for (trigger, path) in self.triggers.watches.drain() {
            if !busy(&self.triggers, &trigger.0) {
                self.triggers.changes.entry(trigger).or_default().add(path, wall);
            }
        }
        self.timers(wall);
        self.pane_output(wall, now);
        self.session_turns(wall);
        self.run_commands(wall);
        self.take_command_output(wall);
        self.take_sorted();
        self.fire(wall);
    }

    /// Timers, every half minute; a session waiting to be trusted waits.
    fn timers(&mut self, wall: SystemTime) {
        if self.triggers.last_timers.elapsed() < TIMER_CHECK {
            return;
        }
        self.triggers.last_timers = Instant::now();
        let mut due = Vec::new();
        for h in &mut self.sessions {
            if h.session.needs_trust {
                continue;
            }
            for s in &mut h.schedules {
                if s.due(wall) {
                    due.push((h.key.clone(), s.message()));
                    s.ran(wall);
                }
            }
        }
        for (key, message) in due {
            self.deliver(&key, &message, false);
        }
    }

    /// What gathered and has settled goes to its session, unless it works
    /// or waits to be trusted (then it keeps).
    fn fire(&mut self, wall: SystemTime) {
        let pending: Vec<Key> = self.triggers.changes.iter().filter(|(_, c)| !c.is_empty()).map(|(k, _)| k.clone()).collect();
        for trigger in pending {
            let Some(h) = self.sessions.iter().find(|h| h.key == trigger.0) else { continue };
            if h.session.in_turn() || h.session.needs_trust {
                continue;
            }
            let job = h.session.filter_job();
            let Some((hits, more)) = self.triggers.changes.get_mut(&trigger).and_then(|c| c.take_ready(wall)) else { continue };
            let Some(schedule) = self.schedule(&trigger).cloned() else { continue };
            // A filter sorts the lines first, on a thread; `take_sorted` delivers.
            if let (Some(rule), Some(job)) = (schedule.filter().map(String::from), job) {
                let tx = self.triggers.sorted.0.clone();
                std::thread::spawn(move || {
                    let count = hits.len();
                    let sorted = job.run(&rule, &hits).map_err(|e| (e, hits));
                    let _ = tx.send((trigger, sorted, count, more));
                });
                continue;
            }
            let quiet = matches!(schedule.on, On::CommandOutput { .. });
            let message = match &schedule.on {
                On::PaneOutput { .. } => schedule.output_message(&hits, more),
                On::CommandOutput { .. } => schedule.command_message(&hits, more, 0),
                On::SessionFinished { session, .. } => {
                    let (conversation, reply) = self.session_reply(session);
                    schedule.session_message(&hits, conversation.as_deref(), reply.as_deref())
                }
                _ => schedule.changed_message(&hits),
            };
            let message = redaction::redact(&message);
            // A watch's output is other people's text.
            if quiet && let Some(h) = self.hosted(&trigger.0) {
                h.session.taint("a watch's output");
            }
            self.deliver(&trigger.0, &message, quiet);
        }
    }

    fn take_sorted(&mut self) {
        while let Ok((trigger, sorted, count, more)) = self.triggers.sorted.1.try_recv() {
            let Some(schedule) = self.schedule(&trigger).cloned() else { continue };
            let message = match sorted {
                Ok(kept) if kept.is_empty() => continue,
                Ok(kept) => schedule.command_message(&kept, more, count - kept.len()),
                Err((why, all)) => format!("{}\n(Titan's filter couldn't sort these, so all came through: {why}.)", schedule.command_message(&all, more, 0)),
            };
            if let Some(h) = self.hosted(&trigger.0) {
                h.session.taint("a watch's output");
            }
            self.deliver(&trigger.0, &redaction::redact(&message), true);
        }
    }

    /// Command triggers that are due run on a thread, one run each at a time.
    fn run_commands(&mut self, wall: SystemTime) {
        let mut due = Vec::new();
        for h in &mut self.sessions {
            for s in &mut h.schedules {
                let trigger = (h.key.clone(), s.id.clone());
                if !s.command_due(wall) || self.triggers.running.contains(&trigger) {
                    continue;
                }
                let On::CommandOutput { command, folder, .. } = &s.on else { continue };
                due.push((trigger, command.clone(), folder.clone()));
                s.ran(wall);
            }
        }
        for (trigger, command, folder) in due {
            self.triggers.running.insert(trigger.clone());
            let tx = self.triggers.ran.0.clone();
            std::thread::spawn(move || {
                let out = triggers::run_command(&command, Path::new(&folder), titan_core::executable::login_shell_path(), triggers::COMMAND_TIMEOUT);
                let _ = tx.send((trigger, out));
            });
        }
    }

    /// A command's run is over: its new lines gather, as a pane's do;
    /// failing runs are told once, after a few in a row.
    fn take_command_output(&mut self, wall: SystemTime) {
        while let Ok((trigger, output)) = self.triggers.ran.1.try_recv() {
            self.triggers.running.remove(&trigger);
            let Some(schedule) = self.schedule(&trigger) else { continue };
            match output {
                Ok(out) => {
                    let (fresh, seen) = triggers::new_lines(schedule.seen.as_deref(), &out);
                    schedule.seen = Some(seen);
                    schedule.failures = 0;
                    if !fresh.is_empty() {
                        let changes = self.triggers.changes.entry(trigger).or_insert_with(|| Changes::new(Duration::ZERO, triggers::LINES_KEPT));
                        for line in fresh {
                            changes.add(line, wall);
                        }
                    }
                }
                Err(why) => {
                    schedule.failures += 1;
                    if schedule.failures == triggers::FAILURES_TOLD {
                        let text = redaction::redact(&schedule.command_failed_message(&why));
                        self.deliver(&trigger.0, &text, false);
                    }
                }
            }
        }
    }

    /// A watched session's conversation id and latest reply.
    fn session_reply(&self, key: &str) -> (Option<String>, Option<String>) {
        let Some(h) = self.sessions.iter().find(|h| h.key == key) else { return (None, None) };
        (h.session.conversation_id().map(String::from), workers::last_reply(&h.session.items).map(String::from))
    }

    /// Session triggers: a watched session's turn ending. Once: told now,
    /// and the check is over. Every time: gathered and spaced. A watched
    /// session ended ends its check.
    fn session_turns(&mut self, wall: SystemTime) {
        let mut over: Vec<(Key, Option<String>)> = Vec::new();
        for (trigger, on) in self.all_triggers() {
            let On::SessionFinished { session, label, every_time } = on else { continue };
            let Some(facts) = self.sessions.iter().find(|h| h.key == session).map(|h| turn_facts(&h.session)) else {
                let text = format!("{} Stopped watching session “{label}” ({session}, id {}): it was closed. This comes from Titan, not the user.", workers::REPORT_MARKER, trigger.1);
                over.push((trigger, Some(text)));
                continue;
            };
            let watch = self.triggers.turns.entry(trigger.clone()).or_insert_with(|| TurnWatch::new(&facts));
            let Some(end) = watch.next(&facts) else { continue };
            if every_time {
                self.triggers.changes.entry(trigger).or_insert_with(|| Changes::new(Duration::from_secs(2), 10)).add(end.describe(), wall);
                continue;
            }
            let (conversation, reply) = self.session_reply(&session);
            let message = self.schedule(&trigger).map(|s| redaction::redact(&s.session_message(&[end.describe()], conversation.as_deref(), reply.as_deref())));
            over.push((trigger, message));
        }
        for (trigger, text) in over {
            self.end_trigger(&trigger, text);
        }
    }

    /// Starts watching session `watched` for `key`'s trigger from now: a
    /// turn it's in now counts when it ends.
    pub(crate) fn watch_turns_from_now(&mut self, key: Key, watched: &str) {
        if let Some(facts) = self.sessions.iter().find(|h| h.key == watched).map(|h| turn_facts(&h.session)) {
            self.triggers.turns.insert(key, TurnWatch::new(&facts));
        }
    }

    /// Pane triggers: the Rex panes they watch are read every few seconds;
    /// new lines are matched against their patterns, and failed commands
    /// count for those watching failures. A pane closed ends its triggers.
    fn pane_output(&mut self, wall: SystemTime, now: Instant) {
        let mut watched: HashMap<String, Vec<(Key, Option<String>, bool)>> = HashMap::new();
        let mut gone = Vec::new();
        for (trigger, on) in self.all_triggers() {
            let On::PaneOutput { pane, label, pattern, failures } = on else { continue };
            if self.panes.iter().any(|p| p.id == pane) {
                watched.entry(pane).or_default().push((trigger, pattern, failures));
            } else {
                gone.push((trigger, pane, label));
            }
        }
        for (trigger, pane, label) in gone {
            let text = format!("{} Stopped watching pane {pane} “{label}” (id {}): it closed. This comes from Titan, not the user.", workers::REPORT_MARKER, trigger.1);
            self.end_trigger(&trigger, Some(text));
        }
        self.triggers.pane_tail.retain(|p, _| watched.contains_key(p));
        self.triggers.pane_exit.retain(|p, _| watched.contains_key(p));
        // What the last read found.
        let reads = match self.triggers.pane_reading.as_ref().map(|rx| rx.try_recv()) {
            Some(Ok(reads)) => {
                self.triggers.pane_reading = None;
                reads
            }
            Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => {
                self.triggers.pane_reading = None;
                Vec::new()
            }
            _ => Vec::new(),
        };
        let mut new_lines: HashMap<String, Vec<String>> = HashMap::new();
        for (pane, read) in reads {
            let Ok((shown, exit)) = read else { continue };
            let lines = triggers::output_lines(&shown);
            let fresh = match self.triggers.pane_tail.get(&pane) {
                Some(tail) => after(tail, &lines),
                // The first read only takes note.
                None => Vec::new(),
            };
            self.triggers.pane_tail.insert(pane.clone(), lines[lines.len().saturating_sub(PANE_TAIL)..].to_vec());
            let before = self.triggers.pane_exit.insert(pane.clone(), exit.clone());
            if let (Some(before), Some(exit)) = (before, exit)
                && before.as_ref() != Some(&exit)
                && let Some(code) = exit_code(&exit).filter(|c| *c != 0)
            {
                let command = self.panes.iter().find(|p| p.id == pane).and_then(|p| p.command.clone()).unwrap_or_else(|| "a command".into());
                let command: String = command.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(120).collect();
                self.triggers.pane_failures.push((pane.clone(), format!("`{command}` exited with {code}")));
            }
            new_lines.insert(pane, fresh);
        }
        let failures = std::mem::take(&mut self.triggers.pane_failures);
        for (pane, on) in &watched {
            let lines = new_lines.get(pane).map(Vec::as_slice).unwrap_or_default();
            for (trigger, pattern, watch_failures) in on {
                if self.triggers.last_busy.get(&trigger.0).is_some_and(|at| now.duration_since(*at) < BUSY) {
                    continue;
                }
                let mut hits: Vec<String> = Vec::new();
                if let Some(pattern) = pattern {
                    if !self.triggers.patterns.contains_key(trigger) {
                        match triggers::regex(pattern) {
                            Ok(re) => {
                                self.triggers.patterns.insert(trigger.clone(), re);
                            }
                            Err(_) => continue,
                        }
                    }
                    let re = &self.triggers.patterns[trigger];
                    hits.extend(lines.iter().filter(|l| re.is_match(l)).cloned());
                }
                if *watch_failures {
                    hits.extend(failures.iter().filter(|(p, _)| p == pane).map(|(_, l)| l.clone()));
                }
                if !hits.is_empty() {
                    let changes = self.triggers.changes.entry(trigger.clone()).or_insert_with(Changes::for_output);
                    for hit in hits {
                        changes.add(hit, wall);
                    }
                }
            }
        }
        // The next read, off the main loop.
        if watched.is_empty() || self.triggers.pane_reading.is_some() || self.triggers.last_pane_poll.elapsed() < PANE_POLL {
            return;
        }
        let Some(rex) = self.rex.clone() else { return };
        self.triggers.last_pane_poll = Instant::now();
        let blocks: Vec<(String, String)> = self.panes.iter().filter(|p| watched.contains_key(&p.id)).map(|p| (p.id.clone(), p.block.clone())).collect();
        let (tx, rx) = channel();
        self.triggers.pane_reading = Some(rx);
        std::thread::spawn(move || {
            let reads = blocks.into_iter().map(|(pane, block)| (pane, rex.capture(&block).and_then(|shown| Ok((shown, rex.status(&block)?.last_exit))))).collect();
            let _ = tx.send(reads);
        });
    }
}

/// The lines of `now` after those the last read ended with (`tail`): the
/// latest place where `tail`'s last lines show again. None found (the
/// pane was cleared, or scrolled far): nothing is news.
fn after(tail: &[String], now: &[String]) -> Vec<String> {
    if tail.is_empty() {
        return now.to_vec();
    }
    // As many of tail's last lines as match, five at most.
    for check in (1..=tail.len().min(5)).rev() {
        let ends = &tail[tail.len() - check..];
        if let Some(i) = (check..=now.len()).rev().find(|&end| now[end - check..end] == *ends) {
            return now[i..].to_vec();
        }
    }
    Vec::new()
}

/// The exit code in Rex's `last_exit`, as JSON.
fn exit_code(last_exit: &str) -> Option<i64> {
    serde_json::from_str::<serde_json::Value>(last_exit).ok()?["exit_code"].as_i64()
}

/// The folders file triggers watch: one watcher each, made when the
/// trigger appears and dropped with it.
#[derive(Default)]
struct Watches {
    watching: HashMap<Key, Watch>,
    /// Folders that couldn't be watched, each tried (and logged) once.
    failed: HashSet<Key>,
}

struct Watch {
    root: PathBuf,
    glob: Option<triggers::Pattern>,
    events: Receiver<::notify::Result<::notify::Event>>,
    _watcher: RecommendedWatcher,
}

impl Watches {
    fn sync(&mut self, wanted: impl Iterator<Item = (Key, String, Option<String>)>) {
        let wanted: Vec<_> = wanted.collect();
        self.watching.retain(|k, _| wanted.iter().any(|(w, _, _)| w == k));
        self.failed.retain(|k| wanted.iter().any(|(w, _, _)| w == k));
        for (key, root, glob) in wanted {
            if self.watching.contains_key(&key) || self.failed.contains(&key) {
                continue;
            }
            match watch(&root, glob.as_deref()) {
                Ok(w) => {
                    self.watching.insert(key, w);
                }
                Err(e) => {
                    eprintln!("titand: can't watch {root}: {e}");
                    self.failed.insert(key);
                }
            }
        }
    }

    /// What changed since last asked: (trigger, path within its folder).
    fn drain(&mut self) -> Vec<(Key, String)> {
        let mut out = Vec::new();
        for (key, w) in &self.watching {
            while let Ok(event) = w.events.try_recv() {
                let Ok(event) = event else { continue };
                // Reading a file isn't changing it.
                if matches!(event.kind, EventKind::Access(_) | EventKind::Any | EventKind::Other) {
                    continue;
                }
                for path in &event.paths {
                    if let Some(relative) = triggers::relevant(&w.root, path, w.glob.as_ref()) {
                        out.push((key.clone(), relative));
                    }
                }
            }
        }
        out
    }
}

fn watch(root: &str, glob: Option<&str>) -> Result<Watch, String> {
    let glob = glob.map(triggers::pattern).transpose()?;
    // FSEvents gives the folder's real path (/private/var for /var).
    let root = std::fs::canonicalize(root).map_err(|e| e.to_string())?;
    let (tx, events) = channel();
    let mut watcher = ::notify::recommended_watcher(tx).map_err(|e| e.to_string())?;
    watcher.watch(&root, RecursiveMode::Recursive).map_err(|e| e.to_string())?;
    Ok(Watch { root, glob, events, _watcher: watcher })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_panes_new_lines_are_those_after_the_last_read() {
        assert_eq!(after(&v(&["a", "b"]), &v(&["a", "b", "c", "d"])), v(&["c", "d"]));
        // The same line again later: the latest place counts.
        assert_eq!(after(&v(&["x", "ok"]), &v(&["x", "ok", "y", "x", "ok", "z"])), v(&["z"]));
        // Scrolled off the top: still found.
        assert_eq!(after(&v(&["a", "b", "c"]), &v(&["b", "c", "d"])), v(&["d"]));
        // Cleared: nothing is news.
        assert!(after(&v(&["a", "b"]), &v(&["q"])).is_empty());
        assert_eq!(exit_code(r#"{"exit_code":2}"#), Some(2));
    }
}
