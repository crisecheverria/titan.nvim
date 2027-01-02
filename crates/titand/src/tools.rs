//! Titan's tools for titand's sessions: what their `titan-mcp` helper hands
//! over on titand's tools socket, one call a line. Workers (start, list,
//! read, send, stop) and reading past sessions are here. The browser is
//! Chrome DevTools MCP, a server of its own (`browser.rs`), so Titan's
//! browser_* tools only point there.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::{Value, json};
use titan_core::control::peer::SocketPeer;
use titan_core::control::tools::{self as agent_tools, result};
use titan_core::session::Effort;
use titan_core::{redaction, session_tools, workers};

use crate::host::{Host, Start};

/// The answer to Titan's own browser_* tools, which titand doesn't have.
const NO_BROWSER_TOOLS: &str = "Titan's browser_* tools aren't in this Titan (it runs in Neovim). \
Use the chrome-devtools server's tools if you have them; else say what you need from a page.";

/// Where titand answers its sessions' tools: `titand-tools.sock` beside its
/// own socket, never Titan GPUI's `browser.sock`.
pub fn socket_beside(main: &Path) -> PathBuf {
    main.with_file_name("titand-tools.sock")
}

impl Host {
    /// One call from a session's helper: `{"agent", "tool", "arguments"}`.
    pub fn tool_call(&mut self, line: &[u8], peer: &SocketPeer) -> Value {
        let Ok(request) = serde_json::from_slice::<Value>(line) else {
            return result("Titan could not read the call.", true);
        };
        let (Some(agent), Some(tool)) = (request["agent"].as_str(), request["tool"].as_str()) else {
            return result("Titan could not read the call.", true);
        };
        if let Some(refusal) = agent_tools::refusal(agent, peer) {
            return result(refusal, true);
        }
        let arguments = request.get("arguments").cloned().unwrap_or(json!({}));
        let (agent, tool) = (agent.to_string(), tool.to_string());
        if self.hosted(&agent).is_none() {
            return result("Titan doesn't know this session.", true);
        }
        if tool == titan_core::taint::TOOL {
            let tainted = self.hosted(&agent).and_then(|h| h.session.tainted.clone());
            return result(tainted.map_or_else(|| "clean".to_string(), |t| format!("tainted: {t}")), false);
        }
        if workers::is_tool(&tool) {
            // A worker gets no workers of its own: its helper lists none,
            // and a call made anyway gets the same answer.
            if self.hosted(&agent).is_some_and(|h| h.parent.is_some()) {
                return result("A worker has no workers of its own: do the work yourself, or say what more it needs.", true);
            }
            return self.worker_tool(&tool, &arguments, &agent);
        }
        if session_tools::is_tool(&tool) {
            let caller = self.session_tools_caller(&agent);
            return session_tools::perform(&tool, &arguments, &caller);
        }
        if tool.starts_with("browser_") || tool == titan_core::control::wire::SCREENSHOT {
            return result(NO_BROWSER_TOOLS, true);
        }
        result(format!("Titan has no tool {tool}"), true)
    }

    fn session_tools_caller(&mut self, agent: &str) -> session_tools::Caller {
        let asking = &self.hosted(agent).expect("checked").session;
        let (home, folder, conversation_id) = (asking.home.clone(), asking.cwd.as_ref().map(|c| c.to_string_lossy().into_owned()), asking.conversation_id().map(String::from));
        let mut open = HashMap::new();
        for h in &self.sessions {
            let s = &h.session;
            if s.home == home
                && let Some(id) = s.conversation_id()
            {
                let status = if s.pending_request().is_some() {
                    "waiting on the user"
                } else if s.in_turn() {
                    "working"
                } else {
                    "idle"
                };
                open.insert(id.to_string(), session_tools::Open { name: s.display_name(), status: status.into() });
            }
        }
        session_tools::Caller { home, folder, conversation_id, open }
    }

    /// The workers `parent` started, oldest first.
    fn workers_of(&self, parent: &str) -> Vec<String> {
        self.sessions.iter().filter(|h| h.parent.as_deref() == Some(parent)).map(|h| h.key.clone()).collect()
    }

    fn listed(&mut self, key: &str) -> Option<Value> {
        let s = &self.hosted(key)?.session;
        let status = if s.needs_trust || s.pending_request().is_some() {
            "waiting on the user"
        } else if s.in_turn() {
            "working"
        } else if matches!(s.state, titan_core::AgentState::Error(_)) {
            "failed"
        } else if workers::last_reply(&s.items).is_some() {
            "done"
        } else {
            "idle"
        };
        let mut v = json!({ "id": key, "name": s.display_name(), "status": status });
        if let Some(cwd) = &s.cwd {
            v["folder"] = json!(titan_core::paths::display(&cwd.to_string_lossy()));
        }
        if s.in_turn() {
            v["activity"] = json!(s.activity);
        }
        if let Some(r) = s.pending_request() {
            v["waitingOn"] = json!(format!("the user to allow {}", r.tool_name));
        }
        Some(v)
    }

    fn worker_tool(&mut self, tool: &str, arguments: &Value, agent: &str) -> Value {
        let text = |k: &str| arguments[k].as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from);
        let mine = self.workers_of(agent);
        match tool {
            "worker_start" => {
                let (Some(task), Some(name)) = (text("task"), text("name")) else {
                    return result("worker_start needs a task and a name", true);
                };
                let name: String = name.chars().take(60).collect();
                let busy = mine.iter().filter(|k| self.hosted(k).is_some_and(|h| h.session.in_turn() || h.session.pending_request().is_some())).count();
                if busy >= workers::MAX_BUSY {
                    return result(format!("{busy} of your workers are busy, and {} is the most at once. Wait for a report before starting another.", workers::MAX_BUSY), true);
                }
                let parent = &self.hosted(agent).expect("checked").session;
                let (parent_name, home) = (parent.display_name(), parent.home.clone());
                let mut folder = match text("folder") {
                    Some(given) => match workers::folder(&given) {
                        Ok(path) => path,
                        Err(problem) => return result(problem, true),
                    },
                    None => match &parent.cwd {
                        Some(cwd) => cwd.to_string_lossy().into_owned(),
                        None => {
                            return result("This session has no folder; give worker_start one.", true);
                        }
                    },
                };
                let effort = match text("effort") {
                    Some(given) => match Effort::parse(&given) {
                        Some(e) => Some(e),
                        None => return result(format!("There is no effort {given}."), true),
                    },
                    None => None,
                };
                let mut place = format!(" in {folder}");
                if arguments["worktree"].as_bool().unwrap_or(false) || text("worktree").as_deref() == Some("true") {
                    let branch = workers::branch(&name, &titan_core::control::new_key()[..6]);
                    // The folder's own last commit: "HEAD" would be the main
                    // checkout's, without what a Space has done.
                    let from = titan_core::worktree::git(&["rev-parse", "HEAD"], &folder, false).unwrap_or_else(|_| "HEAD".into());
                    match titan_core::worktree::Worktree::create(&folder, &branch, &from) {
                        Ok(tree) => {
                            if home.is_trusted(Path::new(&tree.repository)) {
                                let _ = home.trust(Path::new(&tree.path));
                            }
                            place = format!(" on branch {}, in {}", tree.branch, tree.path);
                            folder = tree.path.clone();
                        }
                        Err(e) => return result(format!("Could not make a worktree: {e}."), true),
                    }
                }
                let message = workers::task(&parent_name, &task);
                let key = self.start_session(Start {
                    cwd: PathBuf::from(&folder),
                    home,
                    title: Some(name),
                    text: Some(message),
                    parent: Some(agent.to_string()),
                    model: text("model"),
                    effort,
                    resume: None,
                    kind: crate::host::Kind::Worker,
                    acp: None,
                });
                let needs_trust = self.hosted(&key).is_some_and(|h| h.session.needs_trust);
                if needs_trust {
                    return result(format!("Started {key}{place}, but the user has never trusted that folder: it waits for them, with nothing sent."), false);
                }
                result(format!("Started {key}{place}. It is working; Titan will report back when it finishes or needs the user."), false)
            }
            "worker_list" => {
                let listed: Vec<Value> = mine.iter().filter_map(|k| self.listed(k)).collect();
                if listed.is_empty() {
                    return result("You have no workers open.", false);
                }
                result(serde_json::to_string_pretty(&listed).unwrap_or_default(), false)
            }
            "worker_read" | "worker_send" | "worker_stop" => {
                let Some(given) = text("worker") else {
                    return result(format!("{tool} needs a worker"), true);
                };
                let given = titan_core::worker_tags::tagged(&given).into_iter().next().unwrap_or(given);
                if !mine.contains(&given) {
                    return result(format!("You have no worker {given}; worker_list shows yours."), true);
                }
                let parent_name = self.hosted(agent).map(|h| h.session.display_name()).unwrap_or_default();
                let h = self.hosted(&given).expect("listed");
                match tool {
                    "worker_read" => {
                        let count = arguments["count"].as_u64().map(|c| c.max(1) as usize).unwrap_or(workers::READ_COUNT).min(workers::MAX_READ_COUNT);
                        result(redaction::redact(&workers::transcript(&h.session.items, &h.session.streaming, count, workers::REPLY_LIMIT)), false)
                    }
                    "worker_send" => {
                        let Some(message) = text("text") else {
                            return result("worker_send needs text", true);
                        };
                        if h.session.needs_trust {
                            return result("That worker waits for the user to trust its folder; nothing was sent.", true);
                        }
                        let busy = h.session.in_turn();
                        let sent = workers::message(&parent_name, &message.chars().take(100_000).collect::<String>());
                        h.session.queue(&sent, Vec::new());
                        h.watch = Some(workers::ReportWatch::new(&sent, h.session.in_turn(), h.session.pending_request().map(|r| r.id.clone()), false));
                        let how = if busy { "Queued: it goes in when the running turn ends." } else { "Sent." };
                        result(format!("{how} Titan will report back when it has answered."), false)
                    }
                    _ => {
                        if !h.session.in_turn() {
                            return result("It isn't running a turn; nothing to stop.", false);
                        }
                        h.session.interrupt();
                        result("Stopped its running turn.", false)
                    }
                }
            }
            _ => self.trigger_tool(tool, arguments, agent),
        }
    }

    /// Timers and watches (`triggers.rs`), the summary, and notices.
    fn trigger_tool(&mut self, tool: &str, arguments: &Value, agent: &str) -> Value {
        use titan_core::triggers::{self, On};
        use titan_core::workers::Schedule;
        let text = |k: &str| arguments[k].as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from);
        let number = |k: &str| arguments[k].as_i64().or_else(|| arguments[k].as_f64().map(|f| f as i64)).or_else(|| text(k).and_then(|t| t.parse().ok()));
        let now = SystemTime::now();
        let new_id = || titan_core::control::new_key()[..6].to_string();
        let cwd = self.hosted(agent).and_then(|h| h.session.cwd.clone()).map(|c| c.to_string_lossy().into_owned());
        let full = self.hosted(agent).is_some_and(|h| h.schedules.len() >= Schedule::MOST);
        let too_many = || result(format!("You already have {} recurring checks; stop one first.", Schedule::MOST), true);
        let add = |host: &mut Host, schedule: Schedule| {
            if let Some(h) = host.hosted(agent) {
                h.schedules.push(schedule);
            }
        };
        match tool {
            "worker_ledger" => {
                if !titan_core::config::Settings::load().worker_ledger {
                    return result("The user has the summary turned off (worker-ledger in Titan's config).", false);
                }
                let Some(given) = arguments["text"].as_str() else { return result("worker_ledger needs text", true) };
                let ledger = workers::ledger(given);
                if let Some(space) = self.spaces.spaces.iter_mut().find(|s| s.agent.as_deref() == Some(agent)) {
                    space.ledger = ledger.clone();
                    self.save_spaces();
                }
                let cleared = ledger.is_none();
                if let Some(h) = self.hosted(agent) {
                    h.ledger = ledger;
                }
                result(if cleared { "Cleared." } else { "Updated." }, false)
            }
            "worker_schedule" => {
                let Some(task) = text("task") else { return result("worker_schedule needs a task", true) };
                let Some(every) = number("every_minutes") else { return result("worker_schedule needs every_minutes", true) };
                if full {
                    return too_many();
                }
                let schedule = Schedule::new(&redaction::redact(&task), every, now, new_id());
                let (id, every) = (schedule.id.clone(), Schedule::describe(schedule.every));
                add(self, schedule);
                result(format!("Scheduled {id}: every {every}, first in {every}."), false)
            }
            "worker_listen" => {
                let Some(task) = text("task") else { return result("worker_listen needs a task", true) };
                let Some(folder) = text("folder").or(cwd) else { return result("worker_listen needs a folder", true) };
                let root = match workers::folder(&folder) {
                    Ok(root) => root,
                    Err(e) => return result(e.replace("worker_start's", "worker_listen's"), true),
                };
                let glob = text("glob");
                if let Some(g) = &glob
                    && let Err(e) = triggers::pattern(g)
                {
                    return result(e, true);
                }
                if full {
                    return too_many();
                }
                let trigger = Schedule::listen(&redaction::redact(&task), root, glob, number("for_days"), now, new_id());
                let reply = format!("Listening as {}: {}. You'll get a message when files change; changes you make yourself in a turn don't count.", trigger.id, trigger.when(now));
                add(self, trigger);
                result(reply, false)
            }
            "worker_watch_pane" => {
                let Some(task) = text("task") else { return result("worker_watch_pane needs a task", true) };
                let Some(pane) = text("pane") else { return result("worker_watch_pane needs pane, a shell's id from titan_panes", true) };
                let pattern = text("pattern");
                let failures = arguments["failures"].as_bool().unwrap_or(false) || text("failures").as_deref() == Some("true");
                if pattern.is_none() && !failures {
                    return result("worker_watch_pane needs a pattern, or failures true, or both", true);
                }
                if let Some(p) = &pattern
                    && let Err(e) = triggers::regex(p)
                {
                    return result(e, true);
                }
                // Watching is reading: only a pane this session opened.
                let label = match self.panes.iter().find(|p| p.id == pane) {
                    Some(p) if p.owner == agent => p.command.clone().unwrap_or_else(|| p.name.clone()),
                    Some(_) => return result("That pane belongs to another session; in this Titan a session watches only the panes it opened.", true),
                    None => return result(format!("There is no pane {pane} of yours; titan_panes lists them."), true),
                };
                if full {
                    return too_many();
                }
                let label: String = label.chars().take(60).collect();
                let trigger = Schedule::watch_pane(&redaction::redact(&task), pane, label, pattern, failures, number("for_days"), now, new_id());
                let reply = format!("Watching as {}: {}. You'll get a message when it happens; output while you're in a turn doesn't count.", trigger.id, trigger.when(now));
                add(self, trigger);
                result(reply, false)
            }
            "worker_watch_session" => {
                let Some(task) = text("task") else { return result("worker_watch_session needs a task", true) };
                let Some(session) = text("session") else { return result("worker_watch_session needs session, a session's id", true) };
                if session == agent {
                    return result("A session can't watch itself.", true);
                }
                let home = self.hosted(agent).map(|h| h.session.home.root.clone());
                let Some(watched) = self.hosted(&session) else { return result(format!("There is no session {session} in this Titan."), true) };
                let (label, other_home) = (watched.session.display_name().chars().take(60).collect::<String>(), watched.session.home.root.clone());
                let watched_back = watched.schedules.iter().any(|s| matches!(&s.on, On::SessionFinished { session: w, every_time: true, .. } if w == agent));
                if !titan_core::config::Settings::load().session_tools {
                    return result("The user has turned off reading other sessions (session-tools in Titan's config), so this can't be watched.", true);
                }
                if home.as_ref() != Some(&other_home) {
                    return result("That session runs on another Claude account; only sessions on this one can be watched.", true);
                }
                let every_time = arguments["every_time"].as_bool().unwrap_or(false);
                // Two sessions told after each other's every turn would wake each other for ever.
                if every_time && watched_back {
                    return result("That session already watches this one every time; two sessions can't watch each other every time. Watch it once instead.", true);
                }
                if full {
                    return too_many();
                }
                let trigger = Schedule::watch_session(&redaction::redact(&task), session.clone(), label, every_time, number("for_days"), now, new_id());
                let reply = format!("Watching as {}: {}. You'll get a message when it happens.", trigger.id, trigger.when(now));
                let key = (agent.to_string(), trigger.id.clone());
                add(self, trigger);
                self.watch_turns_from_now(key, &session);
                result(reply, false)
            }
            "worker_watch_command" => {
                let Some(task) = text("task") else { return result("worker_watch_command needs a task", true) };
                let Some(command) = text("command") else { return result("worker_watch_command needs a command", true) };
                if command.chars().count() > triggers::COMMAND_LIMIT {
                    return result(format!("The command is longer than {} characters; put it in a script and run that.", triggers::COMMAND_LIMIT), true);
                }
                let Some(folder) = text("folder").or(cwd) else { return result("worker_watch_command needs a folder", true) };
                let expanded = match folder.strip_prefix('~') {
                    Some(rest) => format!("{}{rest}", titan_core::paths::home_dir().display()),
                    None => folder.clone(),
                };
                let Some(root) = std::fs::canonicalize(&expanded).ok().filter(|p| expanded.starts_with('/') && p.is_dir()) else {
                    return result(format!("There is no folder {folder} (absolute, or starting with ~)."), true);
                };
                let filter = text("filter");
                if filter.as_ref().is_some_and(|f| f.chars().count() > triggers::FILTER_LIMIT) {
                    return result(format!("The filter is longer than {} characters; say it in fewer words.", triggers::FILTER_LIMIT), true);
                }
                if full {
                    return too_many();
                }
                let trigger = Schedule::watch_command(&redaction::redact(&task), command, root.to_string_lossy().into_owned(), filter, number("every_minutes"), number("for_days"), now, new_id());
                let reply = format!(
                    "Watching as {}: {}. The first run is now and only takes note of what's there; you'll get a message when the output has new lines, or if it keeps failing.",
                    trigger.id,
                    trigger.when(now)
                );
                add(self, trigger);
                result(reply, false)
            }
            "worker_notify" => {
                let Some(given) = text("text") else { return result("worker_notify needs text", true) };
                let line: String = given.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default().chars().take(200).collect();
                self.announce(agent, &redaction::redact(&line));
                result("Posted.", false)
            }
            "worker_unschedule" => {
                let id = text("id").unwrap_or_default();
                let Some(h) = self.hosted(agent) else { return result("Titan doesn't know this session.", true) };
                let before = h.schedules.len();
                h.schedules.retain(|s| s.id != id);
                if h.schedules.len() == before { result("You have no schedule with that id.", true) } else { result("Stopped.", false) }
            }
            _ => result(format!("{tool} isn't in this Titan yet (it runs in Neovim)."), true),
        }
    }
}
