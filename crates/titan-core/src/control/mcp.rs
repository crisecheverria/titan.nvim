//! `titan-mcp --agent <key> --socket <path> [--pane <key> --control <path>]`:
//! the MCP server Claude Code starts for Titan's tools (Swift's
//! `titan-ptyd --browser-mcp`). It speaks MCP on stdin and stdout, one
//! JSON-RPC message a line, hands titan_* calls to the control socket as
//! `titan do` does and every other call to `browser.sock`. It holds no
//! state, so a Titan quit and opened again in the middle of a conversation
//! just picks up the next call.

use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use super::tools::{self, Offer, result};
use super::{access, socket, wire};
use crate::config::Settings;

/// How long a tool call may take: long enough for Titan to ask the person
/// first, or for a page to load.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(access::ASK_TIMEOUT.as_secs() + 60);

/// The worker tools a Space's agent gets.
fn space_worker_tools() -> Vec<Value> {
    crate::workers::tools().into_iter().filter(|t| !crate::workers::NOT_FOR_SPACES.contains(&t["name"].as_str().unwrap_or_default())).collect()
}

/// A standalone session's tools (Benji's): the manual, the terminal's,
/// and the families it's offered.
fn standalone_tools(offer: &Offer) -> Vec<Value> {
    let mut list = vec![crate::manual::tool_for(crate::manual::Book::Benji), crate::terminal_tool::tool(), crate::terminal_tool::read_tool()];
    list.extend(crate::terminal_tool::editor_tools());
    list.push(crate::terminal_tool::look_tool());
    let families: [(bool, fn() -> Vec<Value>); 3] =
        [(offer.reminders, crate::reminder_tool::tools), (offer.documents, crate::document_tool::tools), (offer.memory, crate::memory_tool::mcp_tools)];
    list.extend(families.into_iter().filter(|(offered, _)| *offered).flat_map(|(_, tools)| tools()));
    // Lean, with every tool to switch to: Benji restarts it.
    if offer.lean {
        list.push(crate::profile::full_tools_tool());
    }
    if offer.session_tools {
        list.extend(crate::session_tools::tools());
    }
    list
}

/// The tools the helper lists for an offer.
pub fn tool_list(offer: &Offer) -> Vec<Value> {
    if offer.workers_only {
        return space_worker_tools();
    }
    if offer.standalone {
        return standalone_tools(offer);
    }
    if offer.space {
        let list = space_worker_tools();
        return list;
    }
    let mut list = tools::browser_tools();
    list.extend(wire::tools());
    list.push(crate::manual::tool());
    if offer.session_tools {
        list.extend(crate::session_tools::tools());
    }
    if offer.workers {
        list.extend(crate::workers::tools());
    }
    if offer.lean {
        list.push(crate::profile::full_tools_tool());
    }
    list
}

/// Ask Titan at `socket`; when nothing is there, why: remote control off,
/// or Titan not running.
pub fn send(request: &wire::Request, socket: &Path) -> wire::Response {
    if !socket.exists() {
        if Settings::load().remote_control == crate::config::RemoteControlMode::Off {
            return wire::Response::failure(format!(
                "remote control is off. Add `remote-control = true` to {}; Titan takes it up when it next starts.",
                crate::config::display_path()
            ));
        }
        return wire::Response::failure(format!("Titan isn't listening at {}; is it running?", socket.display()));
    }
    let Ok(body) = serde_json::to_vec(request) else { return wire::Response::failure("could not write the request") };
    socket::call(socket, &body, CALL_TIMEOUT)
        .and_then(|answer| serde_json::from_slice(&answer).ok())
        .unwrap_or_else(|| wire::Response::failure(format!("Titan didn't answer at {}; is it running?", socket.display())))
}

/// A titan_ tool call, as the helper gets it; none for another tool.
/// `pane`: the caller's (TITAN_PANE).
pub fn call_titan_tool(name: &str, input: &Value, pane: Option<&str>, control: &Path) -> Option<Value> {
    let answer = |response: wire::Response| result(response.json(), !response.ok);
    match name {
        // Answered here, from the manual built into the helper.
        crate::manual::TOOL => Some(crate::manual::call(input)),
        "titan_actions" => Some(result(wire::action_list(&Settings::load().recipes), false)),
        "titan_panes" => {
            let request = wire::Request { pane: pane.map(String::from), agent: Some(true), ..wire::Request::new("panes") };
            Some(answer(send(&request, control)))
        }
        "titan_do" => {
            let Some(action) = input["action"].as_str().filter(|a| !a.is_empty()) else {
                return Some(result("titan_do needs an action; titan_actions lists them", true));
            };
            let mut arguments = BTreeMap::new();
            if let Some(given) = input["arguments"].as_object() {
                for (key, value) in given {
                    let text = match value {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    };
                    arguments.insert(key.clone(), text);
                }
            }
            if let Some(target) = input["pane"].as_str().filter(|p| !p.is_empty()) {
                arguments.insert("pane".into(), target.into());
            }
            Some(match wire::request(action, &arguments, pane, &Settings::load().recipes, true) {
                Ok(request) => answer(send(&request, control)),
                Err(problem) => result(problem, true),
            })
        }
        _ => None,
    }
}

/// The session asking, as far as the helper can tell without Titan: Claude
/// starts it with the session's environment and in its folder. Which other
/// sessions are open, only Titan knows.
fn local_caller() -> crate::session_tools::Caller {
    crate::session_tools::Caller {
        home: crate::home::ClaudeHome::current(),
        folder: std::env::current_dir().ok().map(|d| d.to_string_lossy().into_owned()),
        conversation_id: None,
        open: Default::default(),
    }
}

/// Serve MCP on `input`/`output` until input ends. `arguments`: the
/// helper's own (`--agent` …). `default_control`: Titan's control socket
/// when `--control` is not given.
/// A standalone session's call the helper answers itself: Benji's manual
/// (its person may have Benji alone), documents and Benji's memory, when
/// offered.
fn answered_here(name: &str, arguments: &Value, offer: &Offer) -> Option<Value> {
    if name == crate::manual::TOOL {
        return Some(crate::manual::call_in(crate::manual::Book::Benji, arguments));
    }
    if offer.documents && crate::document_tool::is_tool(name) {
        // In the session's folder, which is the helper's own.
        return Some(match crate::document_tool::perform(name, arguments, std::env::current_dir().ok().as_deref()) {
            Ok(done) => result(done, false),
            Err(why) => result(why, true),
        });
    }
    if offer.memory && crate::memory_tool::is_tool(name) {
        let said = crate::memory_tool::claude_call_here(name, arguments);
        return Some(result(said.clone(), said.starts_with("Failed: ")));
    }
    None
}

pub fn serve(arguments: &[String], input: impl BufRead, mut output: impl Write, default_control: &Path) {
    let (agent, socket_path, offer) = Offer::parse(arguments);
    let control = offer.control.clone().map(std::path::PathBuf::from).unwrap_or_else(|| default_control.to_path_buf());
    let mut reply = |id: Value, body: Result<Value, Value>| {
        let mut message = json!({"jsonrpc": "2.0", "id": id});
        match body {
            Ok(value) => message["result"] = value,
            Err(error) => message["error"] = error,
        }
        let _ = writeln!(output, "{message}");
        let _ = output.flush();
    };
    for line in input.lines() {
        let Ok(line) = line else { break };
        let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(method) = message["method"].as_str() else { continue };
        // A notification (initialized, cancelled) wants no answer.
        let Some(id) = message.get("id").cloned() else { continue };
        let params = message.get("params").cloned().unwrap_or(json!({}));
        let name = params["name"].as_str().unwrap_or("");
        match method {
            "initialize" => reply(
                id,
                Ok(json!({
                    "protocolVersion": params["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "titan", "version": "1"},
                })),
            ),
            "ping" => reply(id, Ok(json!({}))),
            "tools/list" => reply(id, Ok(json!({"tools": tool_list(&offer)}))),
            "tools/call" => {
                // What the helper doesn't offer, it doesn't pass on; Titan checks again.
                if (offer.space || offer.workers_only) && crate::workers::NOT_FOR_SPACES.contains(&name) {
                    reply(id, Ok(result("A Space's agent can't run commands, so it can't watch one; start a worker to check instead.", true)));
                    continue;
                }
                if offer.workers_only && !crate::workers::is_tool(name) {
                    reply(id, Ok(result("A solo Space's agent has only the worker tools: its workers do the work.", true)));
                    continue;
                }
                let arguments = params.get("arguments").cloned().unwrap_or(json!({}));
                let session_tool = crate::session_tools::is_tool(name) && offer.session_tools;
                if offer.standalone {
                    // The assistant at --socket types or reads it, or asks Reminders.
                    if crate::terminal_tool::is_tool(name) || (offer.reminders && crate::reminder_tool::is_tool(name)) || (offer.lean && name == crate::profile::FULL_TOOLS_TOOL) {
                        let request = json!({"agent": agent, "tool": name, "arguments": arguments});
                        let answer = socket::call(Path::new(&socket_path), request.to_string().as_bytes(), CALL_TIMEOUT)
                            .and_then(|a| serde_json::from_slice::<Value>(&a).ok())
                            .unwrap_or_else(|| result("Benji did not answer; is it running?", true));
                        reply(id, Ok(answer));
                        continue;
                    }
                    let answer = answered_here(name, &arguments, &offer).unwrap_or_else(|| {
                        if session_tool {
                            call_titan_tool(name, &arguments, None, &control).unwrap_or_else(|| crate::session_tools::perform(name, &arguments, &local_caller()))
                        } else {
                            result(format!("{name} needs Titan; this session has only the manual and the session tools."), true)
                        }
                    });
                    reply(id, Ok(answer));
                    continue;
                }
                if let Some(answer) = call_titan_tool(name, &arguments, offer.pane.as_deref(), &control) {
                    reply(id, Ok(answer));
                    continue;
                }
                let request = json!({"agent": agent, "tool": name, "arguments": arguments});
                let answer = socket::call(Path::new(&socket_path), request.to_string().as_bytes(), CALL_TIMEOUT)
                    .and_then(|a| serde_json::from_slice::<Value>(&a).ok())
                    // Session tools need only the transcripts: with Titan gone, answered here.
                    .or_else(|| session_tool.then(|| crate::session_tools::perform(name, &arguments, &local_caller())))
                    .unwrap_or_else(|| result("Titan did not answer: Titan is not running, or the call did not finish in time.", true));
                reply(id, Ok(answer));
            }
            _ => reply(id, Err(json!({"code": -32601, "message": format!("no method {method}")}))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn run(arguments: &[&str], lines: &[Value], control: &Path) -> Vec<Value> {
        let input: String = lines.iter().map(|l| format!("{l}\n")).collect();
        let mut output = Vec::new();
        let args: Vec<String> = arguments.iter().map(|s| s.to_string()).collect();
        serve(&args, input.as_bytes(), &mut output, control);
        String::from_utf8(output).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    #[test]
    fn speaks_mcp_and_forwards_calls() {
        let dir = std::path::PathBuf::from(format!("/tmp/titan-mcp-{}", std::process::id()));
        let browser = dir.join("browser.sock");
        let control = dir.join("control.sock");
        let _b = socket::LineServer::start(
            &browser,
            Arc::new(|line, _| {
                let request: Value = serde_json::from_slice(&line).unwrap();
                result(format!("{} for {}", request["tool"].as_str().unwrap(), request["agent"].as_str().unwrap()), false).to_string().into_bytes()
            }),
        )
        .unwrap();
        let _c = socket::LineServer::start(
            &control,
            Arc::new(|line, _| {
                let request: wire::Request = serde_json::from_slice(&line).unwrap();
                assert_eq!(request.agent, Some(true));
                wire::Response::ok(request.action, request.target.or(request.pane)).json().into_bytes()
            }),
        )
        .unwrap();
        let replies = run(
            &["--agent", "p1", "--socket", browser.to_str().unwrap(), "--pane", "p1", "--workers"],
            &[
                json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}),
                json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
                json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
                json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "browser_snapshot", "arguments": {}}}),
                json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "titan_do", "arguments": {"action": "read_pane", "pane": "s1"}}}),
                json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "titan_do", "arguments": {"action": "send_text", "arguments": {"text": "hi"}}}}),
                json!({"jsonrpc": "2.0", "id": 6, "method": "nope"}),
            ],
            &control,
        );
        assert_eq!(replies.len(), 6, "the notification gets no answer");
        assert_eq!(replies[0]["result"]["protocolVersion"], "2025-06-18");
        let names: Vec<&str> = replies[1]["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"browser_navigate") && names.contains(&"titan_do") && names.contains(&"worker_start") && names.contains(&"session_find"));
        assert_eq!(replies[2]["result"]["content"][0]["text"], "browser_snapshot for p1");
        let text = replies[3]["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("\"pane\":\"s1\"") && text.contains("\"ok\":true"), "{text}");
        // Checked in the helper: an agent's send_text with no pane.
        assert_eq!(replies[4]["result"]["isError"], true);
        assert_eq!(replies[5]["error"]["code"], -32601);

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn tool_names(reply: &Value) -> Vec<String> {
        reply["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect()
    }

    fn text(reply: &Value) -> &str {
        reply["result"]["content"][0]["text"].as_str().unwrap()
    }

    #[test]
    fn standalone_answers_the_manual_and_sessions_itself() {
        let nowhere = Path::new("/tmp/titan-mcp-nowhere/browser.sock");
        let replies = run(
            &["--agent", "a1", "--socket", nowhere.to_str().unwrap(), "--standalone"],
            &[
                json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
                json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "session_read", "arguments": {"session": "no-such-session"}}}),
                json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "titan_manual", "arguments": {}}}),
                json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "browser_snapshot", "arguments": {}}}),
                json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "titan_panes", "arguments": {}}}),
            ],
            nowhere,
        );
        let names = tool_names(&replies[0]);
        assert!(names.contains(&crate::manual::TOOL.to_string()) && names.contains(&"session_find".to_string()));
        assert!(names.contains(&crate::terminal_tool::TOOL.to_string()) && names.contains(&crate::terminal_tool::READ_TOOL.to_string()));
        assert!(names.iter().all(|n| n == crate::manual::TOOL || crate::terminal_tool::is_tool(n) || n.starts_with("session_")), "{names:?}");
        assert!(text(&replies[1]).starts_with("There is no session no-such-session"), "{}", text(&replies[1]));
        assert_eq!(replies[2]["result"]["isError"], false);
        assert!(text(&replies[3]).contains("needs Titan") && text(&replies[4]).contains("needs Titan"));

        // Without session tools, standalone has the manual, the terminal tools and the picture.
        let replies = run(
            &["--agent", "a1", "--socket", nowhere.to_str().unwrap(), "--standalone", "--no-session-tools"],
            &[json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})],
            nowhere,
        );
        assert_eq!(
            tool_names(&replies[0]),
            [crate::manual::TOOL, crate::terminal_tool::TOOL, crate::terminal_tool::READ_TOOL]
                .into_iter()
                .chain(crate::terminal_tool::EDITOR_TOOLS)
                .chain([crate::terminal_tool::LOOK_TOOL])
                .map(String::from)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn reminders_are_listed_when_offered_and_handed_to_benji() {
        let dir = std::path::PathBuf::from(format!("/tmp/titan-mcp-reminders-{}", std::process::id()));
        let benji = dir.join("assistant.sock");
        let _b = socket::LineServer::start(
            &benji,
            Arc::new(|line, _| {
                let request: Value = serde_json::from_slice(&line).unwrap();
                result(format!("{} for {}: {}", request["tool"].as_str().unwrap(), request["agent"].as_str().unwrap(), request["arguments"]["title"]), false).to_string().into_bytes()
            }),
        )
        .unwrap();
        let ask = [
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "reminder_add", "arguments": {"title": "Call Ana"}}}),
        ];
        let replies = run(&["--agent", "a1", "--socket", benji.to_str().unwrap(), "--standalone", "--no-session-tools", "--reminders"], &ask, &benji);
        let names = tool_names(&replies[0]);
        assert!(crate::reminder_tool::TOOLS.iter().all(|t| names.contains(&t.to_string())), "{names:?}");
        assert_eq!(text(&replies[1]), "reminder_add for a1: \"Call Ana\"");

        // Not offered (`reminder-tools = false`): not listed, and not passed on.
        let replies = run(&["--agent", "a1", "--socket", benji.to_str().unwrap(), "--standalone", "--no-session-tools"], &ask, &benji);
        assert!(!tool_names(&replies[0]).iter().any(|n| n.starts_with("reminder_")));
        assert!(text(&replies[1]).contains("needs Titan"), "{}", text(&replies[1]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// tools/list, then a call of `name`.
    fn list_and_call(name: &str, arguments: Value) -> [Value; 2] {
        [
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": name, "arguments": arguments}}),
        ]
    }

    /// A standalone helper with `flags`, and no Benji or Titan to ask.
    fn standalone(flags: &[&str], lines: &[Value]) -> Vec<Value> {
        let nowhere = Path::new("/tmp/titan-mcp-nowhere/browser.sock");
        let mut args = vec!["--agent", "a1", "--socket", nowhere.to_str().unwrap(), "--standalone"];
        args.extend(flags);
        run(&args, lines, nowhere)
    }

    #[test]
    fn documents_are_answered_here_when_offered() {
        let ask = list_and_call("document_read", json!({"path": "/nonexistent/a.docx"}));
        let replies = standalone(&["--documents"], &ask);
        let names = tool_names(&replies[0]);
        assert!(crate::document_tool::TOOLS.iter().all(|t| names.contains(&t.to_string())), "{names:?}");
        assert_eq!(text(&replies[1]), "There is no document at /nonexistent/a.docx.");
        assert_eq!(replies[1]["result"]["isError"], true);

        let replies = standalone(&[], &ask);
        assert!(!tool_names(&replies[0]).iter().any(|n| n.starts_with("document_")));
        assert!(text(&replies[1]).contains("needs Titan"), "{}", text(&replies[1]));
    }

    #[test]
    fn memory_is_answered_here_only_when_shared() {
        let ask = list_and_call("memory_get", json!({"path": "PENDING.md"}));
        let replies = standalone(&["--memory"], &ask);
        let names = tool_names(&replies[0]);
        assert!(crate::memory_tool::NAMES.iter().all(|t| names.contains(&t.to_string())), "{names:?}");
        // What waits for the person's OK never goes to Claude.
        assert!(text(&replies[1]).contains("isn't shared with Claude"), "{}", text(&replies[1]));
        assert_eq!(replies[1]["result"]["isError"], true);

        // Not shared (the default): not listed, and not answered.
        let replies = standalone(&[], &ask);
        assert!(!tool_names(&replies[0]).iter().any(|n| n.starts_with("memory_")));
        assert!(text(&replies[1]).contains("needs Titan"), "{}", text(&replies[1]));
    }

    #[test]
    fn a_lean_benji_session_may_ask_for_every_tool() {
        let nowhere = Path::new("/tmp/titan-mcp-nowhere/browser.sock");
        let ask = [
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": crate::profile::FULL_TOOLS_TOOL, "arguments": {}}}),
        ];
        let replies = run(&["--agent", "a1", "--socket", nowhere.to_str().unwrap(), "--standalone", "--lean"], &ask, nowhere);
        assert!(tool_names(&replies[0]).contains(&crate::profile::FULL_TOOLS_TOOL.to_string()));
        // Handed to Benji, which isn't there.
        assert_eq!(text(&replies[1]), "Benji did not answer; is it running?");
        let replies = run(&["--agent", "a1", "--socket", nowhere.to_str().unwrap(), "--standalone"], &ask, nowhere);
        assert!(!tool_names(&replies[0]).contains(&crate::profile::FULL_TOOLS_TOOL.to_string()));
    }

    #[test]
    fn session_tools_answered_here_when_titan_is_gone() {
        let nowhere = Path::new("/tmp/titan-mcp-nowhere/browser.sock");
        let replies = run(
            &["--agent", "p1", "--socket", nowhere.to_str().unwrap()],
            &[
                json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "session_read", "arguments": {"session": "no-such-session"}}}),
                json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "browser_snapshot", "arguments": {}}}),
            ],
            nowhere,
        );
        assert!(text(&replies[0]).starts_with("There is no session no-such-session"), "{}", text(&replies[0]));
        assert!(text(&replies[1]).starts_with("Titan did not answer"));
    }
}
