//! `titan-mcp --benji [--write] [--mail] [--sessions] [--documents]`: Benji's tools for
//! any agent that speaks MCP (Claude Code, Codex, Cursor, OpenCode, a
//! local model's), over stdin and stdout, one JSON-RPC message a line.
//!
//! Read-only unless asked: the calendar and Reminders' lists. `--write`
//! adds adding and ticking off reminders; `--mail` a summary of the message
//! selected in Mail (made on this Mac); `--sessions` the earlier Claude
//! sessions on this Mac; `--documents` reading Word documents (.docx, .doc,
//! .rtf, .odt), and with `--write` changing them in place and making new
//! ones. Calls are answered by the running Benji, which has macOS's
//! permissions, over `assistant.sock`; sessions and documents are read
//! here, in the agent's folder.
//!
//! The tools run on this Mac, but what they answer goes to the agent that
//! asked, and to whoever runs it: Settings says so where it shows the setup.

use std::io::{BufRead, Write};
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use super::socket;
use super::tools::result;

/// The flag that makes `titan-mcp` this server.
pub const FLAG: &str = "--benji";
/// A summary of the message selected in Mail.
pub const MAIL_TOOL: &str = "mail_summary";
/// Long enough for macOS to ask the person, or for the model to load.
const CALL_TIMEOUT: Duration = Duration::from_secs(90);

/// What is offered, from the flags.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Offer {
    pub write: bool,
    pub mail: bool,
    pub sessions: bool,
    pub documents: bool,
}

impl Offer {
    pub fn parse(arguments: &[String]) -> Self {
        let has = |flag: &str| arguments.iter().any(|a| a == flag);
        Offer { write: has("--write"), mail: has("--mail"), sessions: has("--sessions"), documents: has("--documents") }
    }
}

pub fn mail_tool() -> Value {
    json!({
        "name": MAIL_TOOL,
        "description": "A short summary of the email the user has selected in Apple Mail: what it's about, its dates, and what it asks of them. Made by a model on the user's Mac; the email itself is not returned.",
        "inputSchema": {"type": "object", "properties": {}},
    })
}

/// The tools offered.
pub fn tool_list(offer: &Offer) -> Vec<Value> {
    let mut list = vec![crate::quick_ask::calendar_tool()];
    list.extend(crate::reminder_tool::tools().into_iter().filter(|t| offer.write || crate::reminder_tool::READ_ONLY.contains(&t["name"].as_str().unwrap_or(""))));
    if offer.mail {
        list.push(mail_tool());
    }
    if offer.sessions {
        list.extend(crate::session_tools::tools());
    }
    if offer.documents {
        list.extend(crate::document_tool::tools().into_iter().filter(|t| offer.write || crate::document_tool::READ_ONLY.contains(&t["name"].as_str().unwrap_or(""))));
    }
    list
}

/// Whether `name` is offered: a call for anything else is refused here,
/// whatever the agent sends.
pub fn offers(offer: &Offer, name: &str) -> bool {
    tool_list(offer).iter().any(|t| t["name"] == name)
}

/// Serve MCP on `input`/`output` until input ends, asking Benji at `benji`.
pub fn serve(arguments: &[String], input: impl BufRead, mut output: impl Write, benji: &Path) {
    let offer = Offer::parse(arguments);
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
        let Some(id) = message.get("id").cloned() else { continue };
        let params = message.get("params").cloned().unwrap_or(json!({}));
        match method {
            "initialize" => reply(
                id,
                Ok(json!({
                    "protocolVersion": params["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "benji", "version": "1"},
                    "instructions": "Benji's tools on the user's Mac: their calendar and Apple Reminders. Benji must be running.",
                })),
            ),
            "ping" => reply(id, Ok(json!({}))),
            "tools/list" => reply(id, Ok(json!({"tools": tool_list(&offer)}))),
            "tools/call" => {
                let name = params["name"].as_str().unwrap_or("");
                let arguments = params.get("arguments").cloned().unwrap_or(json!({}));
                let answer = if !offers(&offer, name) {
                    result(format!("Benji doesn't offer {name} here."), true)
                } else if crate::session_tools::is_tool(name) {
                    crate::session_tools::perform(name, &arguments, &caller())
                } else if crate::document_tool::is_tool(name) {
                    let folder = std::env::current_dir().ok();
                    match crate::document_tool::perform(name, &arguments, folder.as_deref()) {
                        Ok(text) => result(text, false),
                        Err(why) => result(why, true),
                    }
                } else {
                    let request = json!({"agent": "mcp", "tool": name, "arguments": arguments});
                    socket::call(benji, request.to_string().as_bytes(), CALL_TIMEOUT)
                        .and_then(|a| serde_json::from_slice::<Value>(&a).ok())
                        .unwrap_or_else(|| result("Benji did not answer: open Benji and try again.", true))
                };
                reply(id, Ok(answer));
            }
            _ => reply(id, Err(json!({"code": -32601, "message": format!("no method {method}")}))),
        }
    }
}

/// Whoever asks: the agent runs as the person, in its folder.
fn caller() -> crate::session_tools::Caller {
    crate::session_tools::Caller {
        home: crate::home::ClaudeHome::current(),
        folder: std::env::current_dir().ok().map(|d| d.to_string_lossy().into_owned()),
        conversation_id: None,
        open: Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(offer: &Offer) -> Vec<String> {
        tool_list(offer).iter().map(|t| t["name"].as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn read_only_unless_asked() {
        assert_eq!(names(&Offer::default()), ["calendar_events", "reminder_lists", "reminder_list"]);
        let all = Offer::parse(&["--benji".into(), "--write".into(), "--mail".into(), "--sessions".into()]);
        let listed = names(&all);
        assert!(listed.contains(&"reminder_add".to_string()) && listed.contains(&MAIL_TOOL.to_string()) && listed.contains(&"session_find".to_string()));
        // Documents: reading only, unless --write too.
        let read = names(&Offer::parse(&["--documents".into()]));
        assert!(read.contains(&"document_read".to_string()) && !read.contains(&"document_edit".to_string()) && !read.contains(&"document_create".to_string()));
        let write = names(&Offer::parse(&["--documents".into(), "--write".into()]));
        assert!(write.contains(&"document_edit".to_string()) && write.contains(&"document_create".to_string()));
    }

    #[test]
    fn refuses_what_it_doesnt_offer() {
        let nowhere = std::env::temp_dir().join(format!("benji-mcp-test-{}", std::process::id()));
        let input = [
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26"}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "reminder_add", "arguments": {"title": "x"}}}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "calendar_events", "arguments": {"from": "2026-12-12", "to": "2026-12-12"}}}),
        ]
        .iter()
        .map(|m| m.to_string())
        .collect::<Vec<_>>()
        .join("\n");
        let mut out = Vec::new();
        serve(&[FLAG.into()], input.as_bytes(), &mut out, &nowhere.join("assistant.sock"));
        let replies: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(replies.len(), 3, "the notification has no answer");
        assert_eq!(replies[0]["result"]["serverInfo"]["name"], "benji");
        assert_eq!(replies[0]["result"]["protocolVersion"], "2025-03-26");
        assert!(replies[1]["result"]["content"][0]["text"].as_str().unwrap().contains("doesn't offer reminder_add"));
        // Offered, but no Benji at the socket.
        assert!(replies[2]["result"]["content"][0]["text"].as_str().unwrap().contains("open Benji"));
    }
}
