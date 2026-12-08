//! Pi (`pi --mode rpc`), the lean coding agent, behind a Titan session:
//! for local models (llama.cpp's Qwen) and any other pi is set up for, with
//! pi's own short prompt and four tools in place of Claude Code's.
//!
//! As with ACP agents (`acp.rs`), Titan's session and feed keep speaking
//! Claude Code's stream-json: `titan-mcp --acp-bridge --agent pi` sits
//! between, and `Translator` here is the translation, with no I/O of its
//! own. Pi's RPC is one JSON record a line: commands in, responses and
//! session events out (`docs/rpc.md` in pi's package).
//!
//! Pi doesn't ask before it acts. Titan's Allow prompts come from a small
//! extension the bridge loads into pi (`GATE_EXTENSION`): before each tool
//! that changes something, it asks through pi's extension UI, which in RPC
//! mode is a request to the client. The translator answers by Titan's
//! permission mode, or asks the person.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::acp::{Output, Start};

/// What the gate's question starts with, before the call as JSON.
const ASK: &str = "titan-permission:";

/// Pi's tools that only look.
const READ_ONLY: &[&str] = &["read", "grep", "find", "ls"];

/// The extension that asks Titan before a tool runs. Its answer is the
/// translator's: "allow", or anything else for no.
pub const GATE_EXTENSION: &str = r#"// Written by Titan: asks Titan before pi runs a tool that changes something.
export default function (pi) {
  const readOnly = new Set(["read", "grep", "find", "ls"]);
  pi.on("tool_call", async (event, ctx) => {
    if (readOnly.has(event.toolName)) return undefined;
    if (!ctx.hasUI) return { block: true, reason: "Titan can't ask the user here." };
    const call = { id: event.toolCallId, tool: event.toolName, input: event.input };
    const answer = await ctx.ui.select("titan-permission:" + JSON.stringify(call), ["allow", "deny"]);
    if (answer !== "allow") return { block: true, reason: "The user said no. Don't try it another way; ask them what they'd like." };
    return undefined;
  });
}
"#;

/// Pi's arguments for a Titan session: RPC mode, the gate, and what the
/// session chose.
pub fn arguments(start: &Start, gate: Option<&Path>) -> Vec<String> {
    let mut args: Vec<String> = vec!["--mode".into(), "rpc".into()];
    if let Some(gate) = gate {
        args.extend(["--extension".into(), gate.to_string_lossy().into_owned()]);
    }
    // The same conversation again, or a new one under that id.
    if let Some(resume) = &start.resume {
        args.extend(["--session-id".into(), resume.clone()]);
    }
    if let Some(model) = start.model.as_ref().filter(|m| !m.is_empty()) {
        args.extend(["--model".into(), model.clone()]);
    }
    if let Some(effort) = start.effort.as_ref().filter(|e| !e.is_empty()) {
        args.extend(["--thinking".into(), effort.clone()]);
    }
    args
}

/// Where pi keeps its settings: `PI_CODING_AGENT_DIR`, else `~/.pi/agent`.
pub fn agent_dir() -> PathBuf {
    std::env::var_os("PI_CODING_AGENT_DIR").filter(|d| !d.is_empty()).map(PathBuf::from).unwrap_or_else(|| crate::paths::home_dir().join(".pi/agent"))
}

/// The models the person set pi up with themselves (`models.json`: their
/// llama.cpp servers and the like), as `provider/id`, which `--model` takes.
pub fn models() -> Vec<String> {
    // A scripted check never reads the person's own pi setup: only one it names.
    if std::env::var_os("TITAN_GPUI_SCRIPT").is_some() && std::env::var_os("PI_CODING_AGENT_DIR").is_none() {
        return Vec::new();
    }
    models_in(&agent_dir().join("models.json"))
}

pub fn models_in(file: &Path) -> Vec<String> {
    let Some(v) = std::fs::read(file).ok().and_then(|d| serde_json::from_slice::<Value>(&d).ok()) else { return Vec::new() };
    let Some(providers) = v["providers"].as_object() else { return Vec::new() };
    let mut found = Vec::new();
    for (provider, p) in providers {
        for model in p["models"].as_array().into_iter().flatten() {
            if let Some(id) = model["id"].as_str().filter(|i| !i.is_empty()) {
                found.push(format!("{provider}/{id}"));
            }
        }
    }
    found
}

/// A question waiting on the person: pi's request id, and what to remember
/// when they say always.
struct Asked {
    pi_id: String,
    tool: String,
    command: Option<String>,
}

pub struct Translator {
    start: Start,
    session_id: Option<String>,
    model: Option<String>,
    window: Option<i64>,
    /// Tokens in the context, as pi last counted them.
    used: Option<i64>,
    /// A run is going: from a prompt sent to `agent_settled`.
    running: bool,
    cancelling: bool,
    /// Messages from Titan not yet sent: before pi said who it is, or
    /// while a run goes.
    queued: Vec<Value>,
    last_text: String,
    /// Why the run failed, as pi said it.
    failed: Option<String>,
    /// Text streaming now: its block has started in Titan.
    streaming_text: bool,
    streaming_thought: bool,
    /// Tool calls shown in the feed, and those among them still running.
    shown: HashSet<String>,
    open: Vec<String>,
    permissions: HashMap<String, Asked>,
    permission_count: usize,
    /// Allowed for the rest of this process: tools, and exact commands.
    always_tools: HashSet<String>,
    always_commands: HashSet<String>,
    edits_allowed: bool,
    init_request: Option<String>,
    commands: Option<Vec<Value>>,
    next_id: u64,
}

impl Translator {
    pub fn new(start: Start) -> Self {
        let edits_allowed = matches!(start.permission_mode.as_deref(), Some("acceptEdits" | "auto"));
        Self {
            start,
            session_id: None,
            model: None,
            window: None,
            used: None,
            running: false,
            cancelling: false,
            queued: Vec::new(),
            last_text: String::new(),
            failed: None,
            streaming_text: false,
            streaming_thought: false,
            shown: HashSet::new(),
            open: Vec::new(),
            permissions: HashMap::new(),
            permission_count: 0,
            always_tools: HashSet::new(),
            always_commands: HashSet::new(),
            edits_allowed,
            init_request: None,
            commands: None,
            next_id: 0,
        }
    }

    /// The first records to pi: who it is, and its `/` commands.
    pub fn start(&mut self) -> Output {
        let mut out = Output::default();
        out.to_agent.push(json!({"id": "titan-state", "type": "get_state"}));
        out.to_agent.push(json!({"id": "titan-commands", "type": "get_commands"}));
        out
    }

    // MARK: - From Titan

    pub fn from_titan(&mut self, message: &Value) -> Output {
        let mut out = Output::default();
        match message["type"].as_str() {
            Some("user") => {
                self.queued.push(message.clone());
                self.send_queued(&mut out);
            }
            Some("control_request") => {
                let id = message["request_id"].as_str().unwrap_or("").to_string();
                match message["request"]["subtype"].as_str() {
                    Some("interrupt") => {
                        self.cancel(&mut out);
                        out.to_titan.push(success(&id, json!({})));
                    }
                    Some("initialize") if self.commands.is_none() => self.init_request = Some(id),
                    Some("initialize") => out.to_titan.push(success(&id, json!({"commands": self.commands.clone().unwrap_or_default()}))),
                    _ => out.to_titan.push(success(&id, json!({}))),
                }
            }
            Some("control_response") => {
                let response = &message["response"];
                let Some(asked) = response["request_id"].as_str().and_then(|id| self.permissions.remove(id)) else { return out };
                let body = &response["response"];
                let allow = body["behavior"] == "allow";
                if allow && let Some(rule) = body["updatedPermissions"].as_array().and_then(|r| r.first()) {
                    // The person's "always": what the question offered.
                    if rule["type"] == "setMode" {
                        self.edits_allowed = true;
                    } else if let Some(command) = asked.command.clone() {
                        self.always_commands.insert(command);
                    } else {
                        self.always_tools.insert(asked.tool.clone());
                    }
                }
                out.to_agent.push(answer(&asked.pi_id, allow));
            }
            _ => {}
        }
        out
    }

    fn send_queued(&mut self, out: &mut Output) {
        if self.session_id.is_none() || self.running || self.queued.is_empty() {
            return;
        }
        let mut message = self.queued.remove(0);
        let content = message["message"]["content"].clone();
        // Echoed as Claude Code does with --replay-user-messages: Titan
        // counts the turn open from here.
        message["isReplay"] = json!(true);
        out.to_titan.push(message);
        self.running = true;
        self.cancelling = false;
        self.failed = None;
        self.last_text.clear();
        let (text, images) = prompt_from(&content);
        self.next_id += 1;
        let mut prompt = json!({"id": format!("titan-prompt-{}", self.next_id), "type": "prompt", "message": text});
        if !images.is_empty() {
            prompt["images"] = json!(images);
        }
        out.to_agent.push(prompt);
    }

    fn cancel(&mut self, out: &mut Output) {
        if !self.running {
            return;
        }
        self.cancelling = true;
        // Questions still waiting are moot: say so to both.
        for (titan_id, asked) in self.permissions.drain() {
            out.to_agent.push(json!({"type": "extension_ui_response", "id": asked.pi_id, "cancelled": true}));
            out.to_titan.push(json!({"type": "control_cancel_request", "request_id": titan_id}));
        }
        out.to_agent.push(json!({"id": "titan-abort", "type": "abort"}));
    }

    // MARK: - From pi

    pub fn from_agent(&mut self, record: &Value) -> Output {
        let mut out = Output::default();
        match record["type"].as_str() {
            Some("response") => self.response(record, &mut out),
            Some("message_update") => {
                self.count(&record["usage"]);
                self.update(&record["assistantMessageEvent"], &mut out);
            }
            Some("message_end") if record["message"]["role"] == "assistant" => {
                let message = &record["message"];
                self.count(&message["usage"]);
                self.end_streams();
                // A call pi made up in one piece, with no stream before it.
                for block in message["content"].as_array().into_iter().flatten() {
                    if block["type"] == "toolCall" {
                        self.show(block, &mut out);
                    }
                }
                if message["stopReason"] == "error" {
                    let why = message["errorMessage"].as_str().filter(|w| !w.is_empty()).unwrap_or("the model gave no answer");
                    self.failed = Some(format!("Pi: {why}"));
                }
            }
            Some("tool_execution_end") => {
                let Some(id) = record["toolCallId"].as_str() else { return out };
                // A call another tool made isn't in the conversation.
                if !self.shown.contains(id) || !self.open.iter().any(|o| o == id) {
                    return out;
                }
                self.open.retain(|o| o != id);
                let said = text_of(&record["result"]["content"]);
                let failed = record["isError"].as_bool().unwrap_or(false);
                let content = if !said.is_empty() {
                    said
                } else if failed {
                    "Failed".into()
                } else {
                    "Done".into()
                };
                out.to_titan.push(self.tool_result(id, &content, failed));
            }
            Some("extension_ui_request") => self.ui_request(record, &mut out),
            Some("auto_retry_end") if record["success"] == false => {
                if let Some(why) = record["finalError"].as_str() {
                    self.failed = Some(format!("Pi: {why}"));
                }
            }
            Some("agent_settled") => self.settled(&mut out),
            _ => {}
        }
        out
    }

    fn response(&mut self, record: &Value, out: &mut Output) {
        let ok = record["success"].as_bool().unwrap_or(false);
        let data = &record["data"];
        match record["id"].as_str().unwrap_or("") {
            "titan-state" => {
                if !ok {
                    let why = record["error"].as_str().unwrap_or("it gave no reason");
                    self.fail(&format!("Pi couldn't start a conversation: {why}"), out);
                    out.finished = true;
                    return;
                }
                self.session_id = data["sessionId"].as_str().map(String::from).or(self.start.resume.clone());
                let model = &data["model"];
                self.model = match (model["provider"].as_str(), model["id"].as_str()) {
                    (Some(provider), Some(id)) => Some(format!("{provider}/{id}")),
                    (None, Some(id)) => Some(id.to_string()),
                    _ => None,
                };
                self.window = model["contextWindow"].as_i64().filter(|w| *w > 0);
                let mut init = json!({"type": "system", "subtype": "init", "session_id": self.session_id.clone().unwrap_or_default()});
                if let Some(model) = &self.model {
                    init["model"] = json!(model);
                }
                out.to_titan.push(init);
                if self.model.is_none() {
                    // Pi starts with no model when the one asked for isn't set up.
                    let wanted = self.start.model.clone().map(|m| format!(" ({m})")).unwrap_or_default();
                    self.fail(&format!("Pi has no model to use{wanted}. Check ~/.pi/agent/models.json and that its server runs, then send your message again."), out);
                    out.finished = true;
                    return;
                }
                self.send_queued(out);
            }
            "titan-commands" => {
                let commands = data["commands"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|c| {
                        let name = c["name"].as_str().filter(|n| !n.is_empty())?;
                        Some(json!({"name": name, "description": c["description"].as_str().unwrap_or("")}))
                    })
                    .collect();
                self.commands = Some(commands);
                self.answer_init(out);
            }
            id if id.starts_with("titan-prompt-") => {
                // Refused before a run began: nothing more will come for it.
                // "handled": a command of pi's took it, with no run either.
                let handled = ok && data["disposition"] == "handled";
                if !ok || handled {
                    if !ok {
                        self.failed = Some(format!("Pi: {}", record["error"].as_str().unwrap_or("it couldn't take the message")));
                    }
                    self.settled(out);
                }
            }
            _ => {}
        }
    }

    fn update(&mut self, event: &Value, out: &mut Output) {
        match event["type"].as_str() {
            Some("text_start") => {}
            Some("text_delta") => {
                let Some(chunk) = event["delta"].as_str().filter(|c| !c.is_empty()) else { return };
                if !self.streaming_text {
                    self.streaming_text = true;
                    out.to_titan.push(delta(json!({"type": "content_block_start", "content_block": {"type": "text", "text": ""}})));
                }
                out.to_titan.push(delta(json!({"type": "content_block_delta", "delta": {"type": "text_delta", "text": chunk}})));
            }
            Some("text_end") => {
                self.streaming_text = false;
                let Some(text) = event["content"].as_str().filter(|t| !t.trim().is_empty()) else { return };
                let mut message = self.assistant(json!([{"type": "text", "text": text}]));
                // The context ring: pi's count, as Claude's usage.
                if let Some(used) = self.used {
                    message["message"]["usage"] = json!({"input_tokens": used});
                }
                out.to_titan.push(message);
                self.last_text = text.to_string();
            }
            Some("thinking_delta") => {
                if !self.streaming_thought {
                    self.streaming_thought = true;
                    out.to_titan.push(delta(json!({"type": "content_block_start", "content_block": {"type": "thinking", "thinking": ""}})));
                }
            }
            Some("thinking_end") => {
                self.streaming_thought = false;
                if let Some(thought) = event["content"].as_str().filter(|t| !t.trim().is_empty()) {
                    out.to_titan.push(self.assistant(json!([{"type": "thinking", "thinking": thought}])));
                }
            }
            Some("toolcall_end") => self.show(&event["toolCall"], out),
            _ => {}
        }
    }

    fn end_streams(&mut self) {
        self.streaming_text = false;
        self.streaming_thought = false;
    }

    /// A tool call, as the feed draws Claude Code's: once.
    fn show(&mut self, call: &Value, out: &mut Output) {
        let Some(id) = call["id"].as_str() else { return };
        if !self.shown.insert(id.to_string()) {
            return;
        }
        self.open.push(id.to_string());
        let (name, input) = tool(call["name"].as_str().unwrap_or("tool"), &call["arguments"], &self.start.cwd);
        out.to_titan.push(delta(json!({"type": "content_block_start", "content_block": {"type": "tool_use", "id": id, "name": name}})));
        out.to_titan.push(self.assistant(json!([{"type": "tool_use", "id": id, "name": name, "input": input}])));
    }

    /// The gate's question, answered by the permission mode or put to the
    /// person; any other dialog (an extension of the person's own) has
    /// nowhere to show here, so it's dismissed.
    fn ui_request(&mut self, record: &Value, out: &mut Output) {
        let Some(pi_id) = record["id"].as_str() else { return };
        let method = record["method"].as_str().unwrap_or("");
        let call = record["title"].as_str().and_then(|t| t.strip_prefix(ASK)).and_then(|c| serde_json::from_str::<Value>(c).ok());
        let Some(call) = call.filter(|_| method == "select") else {
            if matches!(method, "select" | "confirm" | "input" | "editor") {
                out.to_agent.push(json!({"type": "extension_ui_response", "id": pi_id, "cancelled": true}));
            }
            return;
        };
        let pi_tool = call["tool"].as_str().unwrap_or("tool").to_string();
        let command = (pi_tool == "bash").then(|| call["input"]["command"].as_str().unwrap_or("").to_string());
        let edits = matches!(pi_tool.as_str(), "edit" | "write");
        let allowed = self.start.permission_mode.as_deref() == Some("bypassPermissions")
            || READ_ONLY.contains(&pi_tool.as_str())
            || (edits && self.edits_allowed)
            || command.as_ref().is_some_and(|c| self.always_commands.contains(c))
            || self.always_tools.contains(&pi_tool);
        if allowed {
            out.to_agent.push(answer(pi_id, true));
            return;
        }
        let (name, input) = tool(&pi_tool, &call["input"], &self.start.cwd);
        // What "always" would mean, as Claude Code suggests it.
        let suggestion = if edits {
            json!({"type": "setMode", "mode": "acceptEdits", "destination": "session"})
        } else {
            let mut rule = json!({"toolName": name});
            if let Some(command) = &command {
                rule["ruleContent"] = json!(command);
            }
            json!({"type": "addRules", "behavior": "allow", "destination": "session", "rules": [rule]})
        };
        self.permission_count += 1;
        let titan_id = format!("pi-permission-{}", self.permission_count);
        self.permissions.insert(titan_id.clone(), Asked { pi_id: pi_id.to_string(), tool: pi_tool, command });
        let mut request = json!({"subtype": "can_use_tool", "tool_name": name, "input": input, "permission_suggestions": [suggestion]});
        if let Some(id) = call["id"].as_str() {
            request["tool_use_id"] = json!(id);
        }
        out.to_titan.push(json!({"type": "control_request", "request_id": titan_id, "request": request}));
    }

    /// Pi won't go on by itself: the turn is over.
    fn settled(&mut self, out: &mut Output) {
        if !self.running {
            return;
        }
        self.end_streams();
        // Calls that never finished (stopped, or refused) don't run for ever in the feed.
        let failed = self.cancelling;
        for id in std::mem::take(&mut self.open) {
            out.to_titan.push(self.tool_result(&id, if failed { "Stopped" } else { "Done" }, failed));
        }
        self.running = false;
        let session = self.session_id.clone().unwrap_or_default();
        let mut event = json!({"type": "result", "session_id": session, "subtype": "success", "is_error": false, "result": self.last_text});
        if let Some(said) = self.failed.take() {
            out.to_titan.push(self.assistant(json!([{"type": "text", "text": said}])));
            event["subtype"] = json!("error_during_execution");
            event["is_error"] = json!(true);
            event["result"] = json!(said);
        }
        // The context ring's size.
        if let (Some(window), Some(model)) = (self.window, &self.model) {
            event["modelUsage"] = json!({model.clone(): {"contextWindow": window}});
        }
        out.to_titan.push(event);
        self.answer_init(out);
        self.send_queued(out);
    }

    fn count(&mut self, usage: &Value) {
        if let Some(total) = usage["totalTokens"].as_i64().filter(|t| *t > 0) {
            self.used = Some(total);
        }
    }

    fn answer_init(&mut self, out: &mut Output) {
        if let Some(id) = self.init_request.take() {
            out.to_titan.push(success(&id, json!({"commands": self.commands.clone().unwrap_or_default()})));
        }
    }

    fn fail(&mut self, said: &str, out: &mut Output) {
        out.to_titan.push(self.assistant(json!([{"type": "text", "text": said}])));
        out.to_titan.push(json!({"type": "result", "subtype": "error_during_execution", "is_error": true, "result": said}));
        self.answer_init(out);
    }

    fn assistant(&self, content: Value) -> Value {
        json!({
            "type": "assistant",
            "uuid": crate::control::new_key(),
            "session_id": self.session_id.clone().unwrap_or_default(),
            "message": {"role": "assistant", "content": content},
        })
    }

    fn tool_result(&self, id: &str, content: &str, is_error: bool) -> Value {
        json!({
            "type": "user",
            "session_id": self.session_id.clone().unwrap_or_default(),
            "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": content, "is_error": is_error}]},
        })
    }
}

// MARK: - Helpers

fn success(id: &str, response: Value) -> Value {
    json!({"type": "control_response", "response": {"subtype": "success", "request_id": id, "response": response}})
}

fn delta(event: Value) -> Value {
    json!({"type": "stream_event", "event": event})
}

/// The gate's answer.
fn answer(pi_id: &str, allow: bool) -> Value {
    json!({"type": "extension_ui_response", "id": pi_id, "value": if allow { "allow" } else { "deny" }})
}

/// The text of a tool's result (pi's content blocks).
fn text_of(content: &Value) -> String {
    content.as_array().into_iter().flatten().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n")
}

/// A path as the feed opens it: whole.
fn whole(path: &str, cwd: &str) -> String {
    if path.starts_with('/') || path.starts_with('~') || cwd.is_empty() {
        return path.to_string();
    }
    Path::new(cwd).join(path).to_string_lossy().into_owned()
}

/// One of pi's tool calls as Claude Code's, which the feed knows how to
/// draw (a command, a diff, a file to open); another tool keeps its name
/// and what it was given.
fn tool(name: &str, arguments: &Value, cwd: &str) -> (String, Value) {
    let path = || whole(arguments["path"].as_str().unwrap_or(""), cwd);
    match name {
        "read" => {
            let mut input = json!({"file_path": path()});
            for key in ["offset", "limit"] {
                if !arguments[key].is_null() {
                    input[key] = arguments[key].clone();
                }
            }
            ("Read".into(), input)
        }
        "bash" => ("Bash".into(), json!({"command": arguments["command"].as_str().unwrap_or("")})),
        "write" => ("Write".into(), json!({"file_path": path(), "content": arguments["content"].as_str().unwrap_or("")})),
        "edit" => {
            let pair = |e: &Value| json!({"old_string": e["oldText"].as_str().unwrap_or(""), "new_string": e["newText"].as_str().unwrap_or("")});
            let edits: Vec<Value> = match arguments["edits"].as_array() {
                Some(edits) => edits.iter().map(pair).collect(),
                None => vec![pair(arguments)],
            };
            match edits.as_slice() {
                [one] => ("Edit".into(), json!({"file_path": path(), "old_string": one["old_string"], "new_string": one["new_string"]})),
                _ => ("MultiEdit".into(), json!({"file_path": path(), "edits": edits})),
            }
        }
        "grep" => ("Grep".into(), json!({"pattern": arguments["pattern"].as_str().unwrap_or(""), "path": path()})),
        "find" => ("Glob".into(), json!({"pattern": arguments["pattern"].as_str().unwrap_or(""), "path": path()})),
        other => (other.to_string(), if arguments.is_object() { arguments.clone() } else { json!({}) }),
    }
}

/// Titan's message content (Claude's blocks) as pi's prompt: its text, and
/// its pictures.
fn prompt_from(content: &Value) -> (String, Vec<Value>) {
    if let Some(text) = content.as_str() {
        return (text.to_string(), Vec::new());
    }
    let mut text = Vec::new();
    let mut images = Vec::new();
    for block in content.as_array().into_iter().flatten() {
        match block["type"].as_str() {
            Some("text") => text.push(block["text"].as_str().unwrap_or("").to_string()),
            Some("image") => {
                let source = &block["source"];
                if let Some(data) = source["data"].as_str() {
                    images.push(json!({"type": "image", "data": data, "mimeType": source["media_type"].as_str().unwrap_or("image/png")}));
                }
            }
            _ => {}
        }
    }
    (text.join("\n"), images)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start(mode: &str) -> Start {
        Start { cwd: "/tmp/p".into(), model: Some("llama-cpp/qwen4-35b-a3b".into()), permission_mode: Some(mode.into()), ..Default::default() }
    }

    fn user(text: &str) -> Value {
        json!({"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": text}]}})
    }

    /// What pi 1.8.0 answered to get_state, with llama.cpp's Qwen.
    fn state() -> Value {
        json!({"id": "titan-state", "type": "response", "command": "get_state", "success": true, "data": {
            "model": {"id": "qwen4-35b-a3b", "provider": "llama-cpp", "contextWindow": 65536, "maxTokens": 32768},
            "thinkingLevel": "off", "isStreaming": false, "sessionId": "01a24cc6", "messageCount": 0}})
    }

    fn update(event: Value, total: i64) -> Value {
        json!({"type": "message_update", "usage": {"totalTokens": total}, "assistantMessageEvent": event})
    }

    fn ask(id: &str, call: Value) -> Value {
        json!({"type": "extension_ui_request", "id": id, "method": "select", "title": format!("{ASK}{call}"), "options": ["allow", "deny"]})
    }

    /// A translator with pi started and one message sent.
    fn running(mode: &str) -> Translator {
        let mut t = Translator::new(start(mode));
        t.start();
        t.from_agent(&state());
        t.from_titan(&user("go"));
        t
    }

    #[test]
    fn pis_arguments() {
        let mut s = start("manual");
        assert_eq!(arguments(&s, Some(Path::new("/x/gate.ts"))), ["--mode", "rpc", "--extension", "/x/gate.ts", "--model", "llama-cpp/qwen4-35b-a3b"]);
        s.resume = Some("abc".into());
        s.effort = Some("high".into());
        assert_eq!(arguments(&s, None), ["--mode", "rpc", "--session-id", "abc", "--model", "llama-cpp/qwen4-35b-a3b", "--thinking", "high"]);
    }

    #[test]
    fn the_persons_own_models_are_listed() {
        let dir = std::env::temp_dir().join(format!("titan-pi-models-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("models.json");
        std::fs::write(&file, r#"{"providers": {"llama-cpp": {"baseUrl": "http://localhost:8001/v1", "models": [{"id": "qwen4-35b-a3b"}]}, "gemma": {"models": [{"id": "gemma-4-26b"}, {"id": ""}]}}}"#).unwrap();
        let mut found = models_in(&file);
        found.sort();
        assert_eq!(found, ["gemma/gemma-4-26b", "llama-cpp/qwen4-35b-a3b"]);
        assert!(models_in(&dir.join("none.json")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_whole_turn() {
        let mut t = Translator::new(start("manual"));
        let first = t.start();
        assert_eq!(first.to_agent.iter().map(|m| m["type"].as_str().unwrap()).collect::<Vec<_>>(), ["get_state", "get_commands"]);

        // Titan's initialize waits for pi's commands; its message for pi to say who it is.
        assert!(t.from_titan(&json!({"type": "control_request", "request_id": "titan-init", "request": {"subtype": "initialize"}})).to_titan.is_empty());
        assert!(t.from_titan(&user("read fruit.txt")).to_agent.is_empty(), "nothing goes before pi has started");

        let started = t.from_agent(&state());
        assert_eq!((&started.to_titan[0]["subtype"], &started.to_titan[0]["session_id"], &started.to_titan[0]["model"]), (&json!("init"), &json!("01a24cc6"), &json!("llama-cpp/qwen4-35b-a3b")));
        assert_eq!(started.to_titan[1]["isReplay"], true, "the message is echoed as it is taken in");
        assert_eq!((&started.to_agent[0]["type"], &started.to_agent[0]["message"]), (&json!("prompt"), &json!("read fruit.txt")));

        let commands = t.from_agent(&json!({"id": "titan-commands", "type": "response", "command": "get_commands", "success": true,
            "data": {"commands": [{"name": "fix-tests", "description": "Fix failing tests", "source": "prompt"}]}}));
        assert_eq!(commands.to_titan[0]["response"]["request_id"], "titan-init");
        assert_eq!(commands.to_titan[0]["response"]["response"]["commands"][0]["name"], "fix-tests");

        // A second message waits for the run to settle.
        assert!(t.from_titan(&user("and then?")).to_agent.is_empty());

        // Thinking, then a file read: shown as Claude Code's Read, its path whole.
        let thought = t.from_agent(&update(json!({"type": "thinking_delta", "contentIndex": 0, "delta": "hmm"}), 0));
        assert_eq!(thought.to_titan[0]["event"]["content_block"]["type"], "thinking");
        let thought = t.from_agent(&update(json!({"type": "thinking_end", "contentIndex": 0, "content": "hmm, the file"}), 0));
        assert_eq!(thought.to_titan[0]["message"]["content"][0]["thinking"], "hmm, the file");
        let call = json!({"type": "toolCall", "id": "c1", "name": "read", "arguments": {"path": "fruit.txt"}});
        let read = t.from_agent(&update(json!({"type": "toolcall_end", "contentIndex": 1, "toolCall": call}), 1451));
        assert_eq!(read.to_titan[0]["event"]["content_block"]["name"], "Read");
        assert_eq!(read.to_titan[1]["message"]["content"][0]["input"]["file_path"], "/tmp/p/fruit.txt");
        // Reading asks nothing; the message's end doesn't show the call again.
        let gate = t.from_agent(&ask("u1", json!({"id": "c1", "tool": "read", "input": {"path": "fruit.txt"}})));
        assert_eq!((&gate.to_agent[0]["id"], &gate.to_agent[0]["value"]), (&json!("u1"), &json!("allow")));
        assert!(gate.to_titan.is_empty());
        let end = t.from_agent(&json!({"type": "message_end", "message": {"role": "assistant", "content": [call], "stopReason": "toolUse", "usage": {"totalTokens": 1451}}}));
        assert!(end.to_titan.is_empty());
        let result = t.from_agent(&json!({"type": "tool_execution_end", "toolCallId": "c1", "toolName": "read", "result": {"content": [{"type": "text", "text": "apples\npears\n"}]}, "isError": false}));
        assert_eq!(result.to_titan[0]["message"]["content"][0]["tool_use_id"], "c1");
        assert_eq!(result.to_titan[0]["message"]["content"][0]["content"], "apples\npears\n");

        // The answer streams, then lands whole with pi's count of the context.
        let said = t.from_agent(&update(json!({"type": "text_delta", "contentIndex": 0, "delta": "Two"}), 0));
        assert_eq!(said.to_titan[0]["event"]["content_block"]["type"], "text");
        assert_eq!(said.to_titan[1]["event"]["delta"]["text"], "Two");
        let said = t.from_agent(&update(json!({"type": "text_end", "contentIndex": 0, "content": "Two lines."}), 1503));
        assert_eq!(said.to_titan[0]["message"]["content"][0]["text"], "Two lines.");
        assert_eq!(said.to_titan[0]["message"]["usage"]["input_tokens"], 1503);

        // agent_end isn't the end (pi may retry or compact); agent_settled is.
        assert!(t.from_agent(&json!({"type": "agent_end", "messages": []})).to_titan.is_empty());
        let done = t.from_agent(&json!({"type": "agent_settled", "aborted": false}));
        let result = done.to_titan.iter().find(|m| m["type"] == "result").unwrap();
        assert_eq!((&result["subtype"], &result["result"]), (&json!("success"), &json!("Two lines.")));
        assert_eq!(result["modelUsage"]["llama-cpp/qwen4-35b-a3b"]["contextWindow"], 65536);
        // The message that waited goes now.
        assert_eq!(done.to_agent[0]["message"], "and then?");
        assert_eq!(done.to_titan.last().unwrap()["isReplay"], true);
    }

    #[test]
    fn a_command_waits_for_the_person_and_always_is_remembered() {
        let mut t = running("manual");
        let call = json!({"type": "toolCall", "id": "c1", "name": "bash", "arguments": {"command": "wc -l fruit.txt"}});
        t.from_agent(&update(json!({"type": "toolcall_end", "toolCall": call}), 0));
        let asked = t.from_agent(&ask("u1", json!({"id": "c1", "tool": "bash", "input": {"command": "wc -l fruit.txt"}})));
        assert!(asked.to_agent.is_empty(), "pi waits");
        let request = &asked.to_titan[0];
        assert_eq!((&request["request"]["subtype"], &request["request"]["tool_name"], &request["request"]["tool_use_id"]), (&json!("can_use_tool"), &json!("Bash"), &json!("c1")));
        assert_eq!(request["request"]["input"]["command"], "wc -l fruit.txt");
        let rule = &request["request"]["permission_suggestions"][0];
        assert_eq!((&rule["type"], &rule["rules"][0]["ruleContent"]), (&json!("addRules"), &json!("wc -l fruit.txt")));

        // Allowed always: pi goes on, and the same command isn't asked again.
        let id = request["request_id"].as_str().unwrap();
        let yes = t.from_titan(&json!({"type": "control_response", "response": {"request_id": id, "response": {"behavior": "allow", "updatedPermissions": [rule]}}}));
        assert_eq!((&yes.to_agent[0]["type"], &yes.to_agent[0]["id"], &yes.to_agent[0]["value"]), (&json!("extension_ui_response"), &json!("u1"), &json!("allow")));
        let again = t.from_agent(&ask("u2", json!({"id": "c2", "tool": "bash", "input": {"command": "wc -l fruit.txt"}})));
        assert_eq!(again.to_agent[0]["value"], "allow");
        // Another command is asked, and a no is a no.
        let other = t.from_agent(&ask("u3", json!({"id": "c3", "tool": "bash", "input": {"command": "rm fruit.txt"}})));
        let id = other.to_titan[0]["request_id"].as_str().unwrap();
        let no = t.from_titan(&json!({"type": "control_response", "response": {"request_id": id, "response": {"behavior": "deny", "message": "no"}}}));
        assert_eq!((&no.to_agent[0]["id"], &no.to_agent[0]["value"]), (&json!("u3"), &json!("deny")));
    }

    #[test]
    fn edits_show_as_diffs_and_follow_the_permission_mode() {
        // Manual: an edit is asked, as a diff, and "always" allows edits from then on.
        let mut t = running("manual");
        let input = json!({"path": "src/cart.rs", "edits": [{"oldText": "a", "newText": "b"}]});
        let asked = t.from_agent(&ask("u1", json!({"id": "c1", "tool": "edit", "input": input})));
        let request = &asked.to_titan[0]["request"];
        assert_eq!(request["tool_name"], "Edit");
        assert_eq!(request["input"], json!({"file_path": "/tmp/p/src/cart.rs", "old_string": "a", "new_string": "b"}));
        assert_eq!(request["permission_suggestions"][0], json!({"type": "setMode", "mode": "acceptEdits", "destination": "session"}));
        let id = asked.to_titan[0]["request_id"].as_str().unwrap();
        t.from_titan(&json!({"type": "control_response", "response": {"request_id": id, "response": {"behavior": "allow", "updatedPermissions": [request["permission_suggestions"][0]]}}}));
        let write = t.from_agent(&ask("u2", json!({"id": "c2", "tool": "write", "input": {"path": "/tmp/p/new.rs", "content": "x"}})));
        assert_eq!(write.to_agent[0]["value"], "allow");

        // Accept edits: edits go through, commands still ask. Several edits to one file are a MultiEdit.
        let mut t = running("acceptEdits");
        let several = json!({"type": "toolCall", "id": "c1", "name": "edit", "arguments": {"path": "a.rs", "edits": [{"oldText": "a", "newText": "b"}, {"oldText": "c", "newText": "d"}]}});
        let shown = t.from_agent(&update(json!({"type": "toolcall_end", "toolCall": several}), 0));
        assert_eq!(shown.to_titan[1]["message"]["content"][0]["name"], "MultiEdit");
        assert_eq!(shown.to_titan[1]["message"]["content"][0]["input"]["edits"][1]["new_string"], "d");
        assert_eq!(t.from_agent(&ask("u1", json!({"id": "c1", "tool": "edit", "input": {"path": "a.rs"}}))).to_agent[0]["value"], "allow");
        assert_eq!(t.from_agent(&ask("u2", json!({"id": "c2", "tool": "bash", "input": {"command": "ls"}}))).to_titan[0]["type"], "control_request");

        // YOLO asks nothing, also for a tool Titan doesn't know.
        let mut t = running("bypassPermissions");
        assert_eq!(t.from_agent(&ask("u1", json!({"id": "c1", "tool": "bash", "input": {"command": "ls"}}))).to_agent[0]["value"], "allow");
        assert_eq!(t.from_agent(&ask("u2", json!({"id": "c2", "tool": "web_search", "input": {"query": "x"}}))).to_agent[0]["value"], "allow");
    }

    #[test]
    fn stopping_ends_the_turn_and_what_waited() {
        let mut t = running("manual");
        let call = json!({"type": "toolCall", "id": "c1", "name": "bash", "arguments": {"command": "sleep 60"}});
        t.from_agent(&update(json!({"type": "toolcall_end", "toolCall": call}), 0));
        let asked = t.from_agent(&ask("u1", json!({"id": "c1", "tool": "bash", "input": {"command": "sleep 60"}})));
        let id = asked.to_titan[0]["request_id"].clone();

        let stop = t.from_titan(&json!({"type": "control_request", "request_id": "r9", "request": {"subtype": "interrupt"}}));
        assert_eq!(stop.to_agent.iter().map(|m| m["type"].as_str().unwrap()).collect::<Vec<_>>(), ["extension_ui_response", "abort"]);
        assert_eq!(stop.to_agent[0]["cancelled"], true);
        assert_eq!((&stop.to_titan[0]["type"], &stop.to_titan[0]["request_id"]), (&json!("control_cancel_request"), &id));
        assert_eq!(stop.to_titan[1]["response"]["request_id"], "r9");

        // The call that never ran is closed, and the turn ends.
        let done = t.from_agent(&json!({"type": "agent_settled", "aborted": true}));
        assert_eq!(done.to_titan[0]["message"]["content"][0]["is_error"], true);
        assert_eq!(done.to_titan[1]["type"], "result");
        assert!(t.from_agent(&json!({"type": "agent_settled", "aborted": true})).to_titan.is_empty(), "said once");
    }

    #[test]
    fn what_goes_wrong_is_said() {
        // The model's server is down: pi's error ends the turn, as a failure.
        let mut t = running("manual");
        t.from_agent(&json!({"type": "message_end", "message": {"role": "assistant", "content": [], "stopReason": "error", "errorMessage": "Connection error."}}));
        let done = t.from_agent(&json!({"type": "agent_settled", "aborted": false}));
        assert_eq!(done.to_titan[0]["message"]["content"][0]["text"], "Pi: Connection error.");
        assert_eq!((&done.to_titan[1]["subtype"], &done.to_titan[1]["is_error"]), (&json!("error_during_execution"), &json!(true)));

        // No model: said, and the bridge ends.
        let mut t = Translator::new(start("manual"));
        let out = t.from_agent(&json!({"id": "titan-state", "type": "response", "command": "get_state", "success": true, "data": {"sessionId": "s"}}));
        assert!(out.finished);
        assert!(out.to_titan.iter().any(|m| m["type"] == "result" && m["is_error"] == true));

        // A dialog from an extension of the person's own is dismissed, so pi never waits on it.
        let mut t = running("manual");
        let other = t.from_agent(&json!({"type": "extension_ui_request", "id": "u7", "method": "confirm", "title": "Clear session?"}));
        assert_eq!((&other.to_agent[0]["id"], &other.to_agent[0]["cancelled"]), (&json!("u7"), &json!(true)));
        assert!(t.from_agent(&json!({"type": "extension_ui_request", "id": "u8", "method": "notify", "message": "hi"})).to_agent.is_empty());

        // A message pi refuses ends its turn.
        let mut t = running("manual");
        let refused = t.from_agent(&json!({"id": "titan-prompt-1", "type": "response", "command": "prompt", "success": false, "error": "No API key"}));
        assert_eq!(refused.to_titan.last().unwrap()["is_error"], true);
    }
}
