//! Agents other than Claude, spoken to over the Agent Client Protocol (ACP:
//! JSON-RPC 2.0, one message a line on the agent's stdin and stdout). Swift
//! Titan's `AcpBridge.swift`. Pi is one of them too, though it speaks its
//! own RPC: the same bridge runs it, with `pi.rs` translating.
//!
//! Titan's sessions speak Claude Code's stream-json. Rather than teach
//! `AgentSession` and the feed a second protocol, `titan-mcp --acp-bridge`
//! sits between them: it reads stream-json from Titan, as Claude Code would,
//! and runs the agent over ACP, writing back the stream-json Claude Code
//! would have written. `Translator` is that translation, with no I/O of its
//! own, so tests drive it with made-up messages.
//!
//! Beyond Swift's: the agent's `/` commands become Titan's (its answer to
//! Titan's `initialize` waits for them), its `usage_update` fills the
//! context ring, and Titan's effort is its `thought_level`.

mod agents;
mod naming;

use std::collections::HashMap;

use serde_json::{Value, json};

use naming::{field, named};
pub use agents::AcpAgent;
pub use naming::is_known;

/// What a session gives its agent besides the conversation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Given {
    /// Claude Code's `--mcp-config`: the MCP servers it may use.
    pub mcp_config: Option<String>,
    /// What it is told ahead, as Claude's system prompt.
    pub prompt: Option<String>,
}

/// The message that brings what was said earlier (`Start::history`).
pub const HISTORY: &str = "titan_history";

/// The flag `titan-mcp` takes to be the bridge.
pub const BRIDGE_FLAG: &str = "--acp-bridge";

/// `titan-mcp`'s arguments for an agent's bridge.
pub fn bridge_arguments(
    agent: AcpAgent,
    command: &str,
    resume: Option<&str>,
    model: Option<&str>,
    effort: Option<&str>,
    permission_mode: &str,
    given: &Given,
) -> Vec<String> {
    let mut args: Vec<String> =
        [BRIDGE_FLAG, "--agent", agent.key(), "--command", command, "--permission-mode", permission_mode].iter().map(|s| s.to_string()).collect();
    if let Some(resume) = resume {
        args.extend(["--resume".into(), resume.into()]);
    }
    if let Some(model) = model.filter(|m| !m.is_empty()) {
        args.extend(["--model".into(), model.into()]);
    }
    if let Some(effort) = effort.filter(|e| !e.is_empty()) {
        args.extend(["--effort".into(), effort.into()]);
    }
    for (flag, value) in [("--mcp-config", &given.mcp_config), ("--prompt", &given.prompt)] {
        if let Some(value) = value.as_ref().filter(|v| !v.is_empty()) {
            args.extend([flag.into(), value.clone()]);
        }
    }
    args
}

/// What one step produced: lines for Titan (stream-json) and for the agent (ACP).
#[derive(Default, Debug)]
pub struct Output {
    pub to_titan: Vec<Value>,
    pub to_agent: Vec<Value>,
    /// The agent can't go on (it refused to start a session): end the bridge.
    pub finished: bool,
}

#[derive(Clone, Copy, Debug)]
enum Pending {
    Initialize,
    Session { loading: bool },
    Prompt,
    /// Its sign-in, in the person's browser.
    SignIn,
    /// The mode: what it may do without asking.
    Mode,
    Setting,
}

#[derive(Clone, Debug, Default)]
struct ToolCall {
    name: String,
    input: Value,
    title: String,
    output: String,
    shown: bool,
    finished: bool,
    order: usize,
}

/// Asked of the bridge on its command line.
#[derive(Clone, Debug, Default)]
pub struct Start {
    pub cwd: String,
    pub resume: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permission_mode: Option<String>,
    pub given: Given,
    /// Titan has nothing of the conversation it resumes: tell it.
    pub history: bool,
}

pub struct Translator {
    agent: AcpAgent,
    start: Start,
    next_id: i64,
    pending: HashMap<i64, Pending>,
    session_id: Option<String>,
    model: Option<String>,
    /// Its models, for Titan's menu: `id` and `name`.
    models: Vec<Value>,
    /// Replayed history while a session loads: kept for Titan only if it
    /// asked (`Start::history`), as it mostly has its own feed.
    loading: bool,
    earlier: Vec<(bool, String)>,
    /// The next replayed words start a message of their own.
    apart: bool,
    prompting: bool,
    /// Settings asked for and not yet answered: no prompt goes before them,
    /// or it could run in a mode that asks less than the person chose.
    settling: usize,
    /// Its browser sign-in, when it says it has one; taken once tried.
    sign_in: Option<&'static str>,
    /// What to tell it with the first message, where it takes no system prompt.
    preface: Option<String>,
    /// Messages from Titan not yet sent: before the session exists, or
    /// while a prompt runs (ACP takes one prompt at a time).
    queued: Vec<Value>,
    text: String,
    thought: String,
    last_text: String,
    tools: HashMap<String, ToolCall>,
    tool_order: usize,
    /// Titan's permission request ids → the agent's request id and its options.
    permissions: HashMap<String, (Value, Vec<Value>)>,
    permission_count: usize,
    cancelling: bool,
    /// Titan's `initialize`, answered once the agent's commands are known.
    init_request: Option<String>,
    commands: Option<Vec<Value>>,
    /// The agent's context: tokens used and the window's size.
    usage: Option<(i64, i64)>,
}

impl Translator {
    pub fn new(agent: AcpAgent, start: Start) -> Self {
        Self {
            agent,
            start,
            next_id: 1,
            pending: HashMap::new(),
            session_id: None,
            model: None,
            models: Vec::new(),
            loading: false,
            earlier: Vec::new(),
            apart: false,
            prompting: false,
            settling: 0,
            sign_in: None,
            preface: None,
            queued: Vec::new(),
            text: String::new(),
            thought: String::new(),
            last_text: String::new(),
            tools: HashMap::new(),
            tool_order: 0,
            permissions: HashMap::new(),
            permission_count: 0,
            cancelling: false,
            init_request: None,
            commands: None,
            usage: None,
        }
    }

    // MARK: - Starting

    /// The first message to the agent.
    pub fn start(&mut self) -> Output {
        let mut out = Output::default();
        // Titan reads and writes no files and runs no terminals for the
        // agent: it uses its own tools for those.
        let params = json!({
            "protocolVersion": 1,
            "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false},
        });
        out.to_agent.push(self.request("initialize", params, Pending::Initialize));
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
                    // Its answer lists the `/` commands: kept until the agent says them.
                    Some("initialize") if self.commands.is_none() => self.init_request = Some(id),
                    Some("initialize") => out.to_titan.push(success(&id, json!({"commands": self.commands.clone().unwrap_or_default()}))),
                    // apply_flag_settings and the rest: nothing to do.
                    _ => out.to_titan.push(success(&id, json!({}))),
                }
            }
            Some("control_response") => {
                let response = &message["response"];
                let Some(id) = response["request_id"].as_str() else { return out };
                let Some((agent_id, options)) = self.permissions.remove(id) else { return out };
                let body = &response["response"];
                let allow = body["behavior"] == "allow";
                let always = allow && !body["updatedPermissions"].is_null();
                let outcome = match option(&options, allow, always) {
                    Some(option) => json!({"outcome": "selected", "optionId": option}),
                    None => json!({"outcome": "cancelled"}),
                };
                out.to_agent.push(json!({"jsonrpc": "2.0", "id": agent_id, "result": {"outcome": outcome}}));
            }
            _ => {}
        }
        out
    }

    fn send_queued(&mut self, out: &mut Output) {
        let Some(session) = self.session_id.clone() else { return };
        if self.prompting || self.settling > 0 || self.queued.is_empty() {
            return;
        }
        let mut message = self.queued.remove(0);
        // Echoed as Claude Code does with --replay-user-messages: Titan
        // counts the turn open from here.
        let content = message["message"]["content"].clone();
        message["isReplay"] = json!(true);
        out.to_titan.push(message);
        self.prompting = true;
        self.cancelling = false;
        self.last_text.clear();
        let mut prompt = prompt_from(&content);
        if let Some(preface) = self.preface.take() {
            prompt.insert(0, json!({"type": "text", "text": preface}));
        }
        out.to_agent.push(self.request("session/prompt", json!({"sessionId": session, "prompt": prompt}), Pending::Prompt));
    }

    fn cancel(&mut self, out: &mut Output) {
        let Some(session) = self.session_id.clone() else { return };
        if !self.prompting {
            return;
        }
        self.cancelling = true;
        out.to_agent.push(json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": session}}));
        // Questions still waiting are moot: say so to both.
        for (titan_id, (agent_id, _)) in self.permissions.drain() {
            out.to_agent.push(json!({"jsonrpc": "2.0", "id": agent_id, "result": {"outcome": {"outcome": "cancelled"}}}));
            out.to_titan.push(json!({"type": "control_cancel_request", "request_id": titan_id}));
        }
    }

    // MARK: - From the agent

    pub fn from_agent(&mut self, message: &Value) -> Output {
        let mut out = Output::default();
        if let Some(method) = message["method"].as_str() {
            let params = &message["params"];
            if !message["id"].is_null() {
                self.agent_request(method, message["id"].clone(), params, &mut out);
            } else if method == "session/update" {
                let update = &params["update"];
                // Commands and usage count, also while an old conversation loads.
                match update["sessionUpdate"].as_str() {
                    Some("available_commands_update") => self.take_commands(update, &mut out),
                    Some("usage_update") => {
                        if let (Some(used), Some(size)) = (update["used"].as_i64(), update["size"].as_i64()) {
                            self.usage = Some((used, size));
                        }
                    }
                    _ if self.loading => self.replayed(update),
                    _ => self.update(update, &mut out),
                }
            }
            return out;
        }
        let Some(kind) = message["id"].as_i64().and_then(|id| self.pending.remove(&id)) else { return out };
        let result = &message["result"];
        let error = message.get("error").filter(|e| !e.is_null());
        match kind {
            Pending::Initialize => self.initialized(result, error, &mut out),
            Pending::SignIn => self.signed_in(error, &mut out),
            Pending::Session { loading } => self.opened(result, error, loading, &mut out),
            Pending::Prompt => self.answered(result, error, &mut out),
            Pending::Mode => self.settled(error, &mut out),
            Pending::Setting => self.settled(None, &mut out),
        }
        out
    }

    /// It runs: its conversation next.
    fn initialized(&mut self, result: &Value, error: Option<&Value>, out: &mut Output) {
        if let Some(error) = error {
            self.fail(&format!("{} didn't start: {}", self.agent.name(), describe(error)), out);
            out.finished = true;
            return;
        }
        let methods = result["authMethods"].as_array();
        self.sign_in = self.agent.browser_sign_in().filter(|id| methods.is_some_and(|all| all.iter().any(|m| m["id"] == *id)));
        let resume = self.start.resume.clone();
        self.open(resume, out);
    }

    fn signed_in(&mut self, error: Option<&Value>, out: &mut Output) {
        if let Some(error) = error {
            self.fail(&format!("You're not signed in to {}: {}. Send your message again to retry.", self.agent.name(), describe(error)), out);
            out.finished = true;
            return;
        }
        let resume = self.start.resume.clone();
        self.open(resume, out);
    }

    /// A setting is in (`error`: the mode was refused); the last one lets
    /// the messages go.
    fn settled(&mut self, error: Option<&Value>, out: &mut Output) {
        self.settling = self.settling.saturating_sub(1);
        if let Some(error) = error {
            self.wont_ask(&describe(error), out);
            return;
        }
        self.send_queued(out);
    }

    /// What was said earlier, as the agent replays it, in pieces.
    fn replayed(&mut self, update: &Value) {
        let mine = match update["sessionUpdate"].as_str() {
            Some("user_message_chunk") => true,
            Some("agent_message_chunk") => false,
            Some("tool_call") => {
                self.apart = true;
                return;
            }
            _ => return,
        };
        let Some(mut text) = text_of(&update["content"]).filter(|_| self.start.history) else { return };
        // What Titan told it ahead of the first message isn't the person's.
        if let Some(rest) = self.start.given.prompt.as_deref().filter(|_| mine).and_then(|p| text.strip_prefix(p)) {
            text = rest.trim_start().to_string();
        }
        let apart = std::mem::take(&mut self.apart);
        match self.earlier.last_mut().filter(|(who, _)| *who == mine && !apart) {
            Some((_, said)) => said.push_str(&text),
            None => self.earlier.push((mine, text)),
        }
    }

    /// Its conversation, or why there is none.
    fn opened(&mut self, result: &Value, error: Option<&Value>, loading: bool, out: &mut Output) {
        self.loading = false;
        if let Some(error) = error {
            return self.not_opened(error, loading, out);
        }
        self.session_id = result["sessionId"].as_str().map(String::from).or(self.start.resume.clone());
        if !self.configure(result, out) {
            return;
        }
        let mut init = json!({"type": "system", "subtype": "init", "session_id": self.session_id.clone().unwrap_or_default()});
        if let Some(model) = &self.model {
            init["model"] = json!(model);
        }
        init["models"] = json!(self.models);
        let earlier: Vec<_> = std::mem::take(&mut self.earlier).into_iter().filter(|(_, text)| !text.trim().is_empty()).collect();
        if !earlier.is_empty() {
            out.to_titan.push(json!({"type": "system", "subtype": HISTORY, "messages": earlier}));
        }
        out.to_titan.push(init);
        self.send_queued(out);
    }

    /// Signed out, the conversation gone, or no way to start one.
    fn not_opened(&mut self, error: &Value, loading: bool, out: &mut Output) {
        if signed_out(error)
            && let Some(method) = self.sign_in.take()
        {
            let said = format!("Sign in to {} in the browser window that opens. Your message goes once you have.", self.agent.name());
            out.to_titan.push(self.assistant(json!([{"type": "text", "text": said}])));
            out.to_agent.push(self.request("authenticate", json!({"methodId": method}), Pending::SignIn));
            return;
        }
        if loading && !signed_out(error) {
            // The conversation is gone on the agent's side: start a new one.
            self.open(None, out);
            let said = format!("{} couldn't load the earlier conversation ({}), so this is a new one.", self.agent.name(), describe(error));
            out.to_titan.push(self.assistant(json!([{"type": "text", "text": said}])));
            return;
        }
        let said = sign_in_hint(error, self.agent);
        self.fail(&said, out);
        out.finished = true;
        return;
    }

    /// A turn ended.
    fn answered(&mut self, result: &Value, error: Option<&Value>, out: &mut Output) {
        self.flush(out);
        self.close_tools(out);
        self.prompting = false;
        let session = self.session_id.clone().unwrap_or_default();
        let mut event = json!({"type": "result", "session_id": session, "result": self.last_text});
        if let Some(error) = error {
            let said = format!("{}: {}", self.agent.name(), describe(error));
            out.to_titan.push(self.assistant(json!([{"type": "text", "text": said}])));
            event["subtype"] = json!("error_during_execution");
            event["is_error"] = json!(true);
            event["result"] = json!(said);
        } else {
            let subtype = match result["stopReason"].as_str() {
                Some("max_tokens" | "max_turn_requests") => "error_max_turns",
                Some("refusal") => "error_during_execution",
                _ => "success",
            };
            event["subtype"] = json!(subtype);
            event["is_error"] = json!(subtype != "success");
        }
        // The context ring's size.
        if let (Some((_, size)), Some(model)) = (self.usage, &self.model) {
            event["modelUsage"] = json!({model.clone(): {"contextWindow": size}});
        }
        out.to_titan.push(event);
        // Titan's initialize, if the agent never listed commands.
        self.answer_init(out);
        self.send_queued(out);
    }

    /// Its conversation `resume`, or a new one: with the servers it may use
    /// and what it is told ahead.
    fn open(&mut self, resume: Option<String>, out: &mut Output) {
        let given = &self.start.given;
        let mut params = json!({"cwd": self.start.cwd, "mcpServers": servers(given.mcp_config.as_deref())});
        match (self.agent, given.prompt.clone()) {
            (AcpAgent::Antigravity, Some(prompt)) => params["_meta"] = json!({"antigravity": {"systemPrompt": {"append": prompt}}}),
            // It takes no system prompt: said ahead of a new conversation's first message.
            (_, prompt) => self.preface = prompt.filter(|_| resume.is_none()),
        }
        self.loading = resume.is_some();
        let (method, loading) = match resume {
            Some(id) => {
                params["sessionId"] = json!(id);
                ("session/load", true)
            }
            None => ("session/new", false),
        };
        out.to_agent.push(self.request(method, params, Pending::Session { loading }));
    }

    /// The mode the person chose can't be had: nothing runs in another.
    fn wont_ask(&mut self, why: &str, out: &mut Output) {
        self.fail(&format!("{} couldn't be set to ask as you chose ({why}), so it wasn't started.", self.agent.name()), out);
        out.finished = true;
    }

    fn set(&mut self, method: &str, params: Value, kind: Pending, out: &mut Output) {
        self.settling += 1;
        out.to_agent.push(self.request(method, params, kind));
    }

    /// The model, mode and thinking level Titan asked for, among the
    /// agent's. False: it has no mode that asks as the person chose.
    fn configure(&mut self, result: &Value, out: &mut Output) -> bool {
        let Some(session) = self.session_id.clone() else { return true };
        self.configure_model(&session, result, out);
        let modes = &result["modes"];
        if let Some(available) = modes["availableModes"].as_array().filter(|a| !a.is_empty()) {
            let ids: Vec<&str> = available.iter().filter_map(|m| m["id"].as_str()).collect();
            let Some(mode) = mode_for(self.start.permission_mode.as_deref(), &ids) else {
                self.wont_ask("it has no such mode", out);
                return false;
            };
            if Some(mode) != modes["currentModeId"].as_str() {
                self.set("session/set_mode", json!({"sessionId": session, "modeId": mode}), Pending::Mode, out);
            }
        }
        // Titan's effort, as the agent's thinking level when it has one.
        if let Some(effort) = self.start.effort.clone()
            && let Some(option) = config_option(result, "thought_level")
        {
            let values: Vec<&str> = option["options"].as_array().map(|o| o.iter().filter_map(|v| v["value"].as_str()).collect()).unwrap_or_default();
            if let Some(level) = level_for(&effort, &values)
                && Some(level) != option["currentValue"].as_str()
            {
                self.set("session/set_config_option", json!({"sessionId": session, "configId": option["id"], "value": level}), Pending::Setting, out);
            }
        }
        true
    }

    /// Its models are a list of their own (agy), or one of its options (Mistral).
    fn configure_model(&mut self, session: &str, result: &Value, out: &mut Output) {
        let models = &result["models"];
        let option = config_option(result, "model").filter(|_| models.is_null());
        let current = option.map_or(&models["currentModelId"], |o| &o["currentValue"]);
        self.model = current.as_str().map(String::from);
        let available: Vec<Value> = match option {
            Some(o) => o["options"].as_array().into_iter().flatten().map(|m| json!({"modelId": m["value"], "name": m["name"]})).collect(),
            None => models["availableModels"].as_array().cloned().unwrap_or_default(),
        };
        let named = |m: &Value| json!({"id": m["modelId"], "name": m["name"].as_str().or(m["modelId"].as_str())});
        self.models = available.iter().filter(|m| m["modelId"].is_string()).map(named).collect();
        let Some(found) = self.start.model.as_deref().and_then(|wanted| match_model(wanted, &available)) else { return };
        if self.model.as_deref() != Some(found.as_str()) {
            match option {
                Some(o) => self.set("session/set_config_option", json!({"sessionId": session, "configId": o["id"], "value": found}), Pending::Setting, out),
                None => self.set("session/set_model", json!({"sessionId": session, "modelId": found}), Pending::Setting, out),
            }
        }
        self.model = Some(found);
    }

    fn take_commands(&mut self, update: &Value, out: &mut Output) {
        let listed = update["availableCommands"].as_array().cloned().unwrap_or_default();
        let commands: Vec<Value> = listed
            .iter()
            .filter_map(|c| {
                let name = c["name"].as_str().filter(|n| !n.is_empty())?;
                let mut command = json!({"name": name, "description": c["description"].as_str().unwrap_or("")});
                if let Some(hint) = c["input"]["hint"].as_str() {
                    command["argumentHint"] = json!(hint);
                }
                Some(command)
            })
            .collect();
        self.commands = Some(commands);
        self.answer_init(out);
    }

    fn answer_init(&mut self, out: &mut Output) {
        if let Some(id) = self.init_request.take() {
            out.to_titan.push(success(&id, json!({"commands": self.commands.clone().unwrap_or_default()})));
        }
    }

    fn agent_request(&mut self, method: &str, id: Value, params: &Value, out: &mut Output) {
        if method != "session/request_permission" {
            // fs/ and terminal/ were not offered; anything else is unknown.
            out.to_agent.push(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("Titan doesn't support {method}")}}));
            return;
        }
        let call = &params["toolCall"];
        let call_id = call["toolCallId"].as_str().map(String::from).unwrap_or_else(|| format!("acp-tool-{}", crate::control::new_key()));
        self.flush(out);
        self.merge(call, &call_id);
        self.show(&call_id, out);
        let tool = self.tools.get(&call_id).cloned().unwrap_or_default();
        self.permission_count += 1;
        let titan_id = format!("acp-permission-{}", self.permission_count);
        self.permissions.insert(titan_id.clone(), (id, params["options"].as_array().cloned().unwrap_or_default()));
        let mut request = json!({"subtype": "can_use_tool", "tool_name": tool.name, "input": tool.input, "tool_use_id": call_id});
        if !tool.title.is_empty() {
            request["description"] = json!(tool.title);
        }
        out.to_titan.push(json!({"type": "control_request", "request_id": titan_id, "request": request}));
    }

    fn update(&mut self, update: &Value, out: &mut Output) {
        match update["sessionUpdate"].as_str() {
            Some("agent_message_chunk") => {
                let Some(chunk) = text_of(&update["content"]).filter(|c| !c.is_empty()) else { return };
                if !self.thought.is_empty() {
                    self.flush_thought(out);
                }
                if self.text.is_empty() {
                    out.to_titan.push(delta(json!({"type": "content_block_start", "content_block": {"type": "text", "text": ""}})));
                }
                self.text.push_str(&chunk);
                out.to_titan.push(delta(json!({"type": "content_block_delta", "delta": {"type": "text_delta", "text": chunk}})));
            }
            Some("agent_thought_chunk") => {
                let Some(chunk) = text_of(&update["content"]).filter(|c| !c.is_empty()) else { return };
                if !self.text.is_empty() {
                    self.flush(out);
                }
                if self.thought.is_empty() {
                    out.to_titan.push(delta(json!({"type": "content_block_start", "content_block": {"type": "thinking", "thinking": ""}})));
                }
                self.thought.push_str(&chunk);
            }
            Some("tool_call" | "tool_call_update") => {
                let Some(id) = update["toolCallId"].as_str().map(String::from) else { return };
                self.flush(out);
                self.merge(update, &id);
                self.show(&id, out);
                match update["status"].as_str() {
                    Some("completed") => self.finish(&id, false, out),
                    Some("failed") => self.finish(&id, true, out),
                    _ => {}
                }
            }
            Some("plan") => {
                let todos: Vec<Value> = update["entries"]
                    .as_array()
                    .map(|entries| {
                        entries
                            .iter()
                            .map(|e| {
                                let content = e["content"].as_str().unwrap_or("");
                                json!({"content": content, "activeForm": content, "status": e["status"].as_str().unwrap_or("pending")})
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                self.flush(out);
                self.tool_order += 1;
                let id = format!("acp-plan-{}", self.tool_order);
                out.to_titan.push(self.assistant(json!([{"type": "tool_use", "id": id, "name": "TodoWrite", "input": {"todos": todos}}])));
                out.to_titan.push(self.tool_result(&id, "Plan updated", false));
            }
            // user_message_chunk (Titan has the person's words already),
            // current_mode_update, config_option_update: nothing to show.
            _ => {}
        }
    }

    // MARK: - Tools

    /// What an ACP tool call says, folded into what Titan's feed draws: one
    /// of Claude Code's tool names where the kind matches, with its inputs.
    fn merge(&mut self, call: &Value, id: &str) {
        self.tool_order += 1;
        let order = self.tool_order;
        let tool = self.tools.entry(id.to_string()).or_insert_with(|| ToolCall { name: "Tool".into(), input: json!({}), order, ..Default::default() });
        if let Some(title) = call["title"].as_str().filter(|t| !t.is_empty()) {
            tool.title = title.into();
        }
        let raw = &call["rawInput"];
        let path = call["locations"][0]["path"]
            .as_str()
            .map(String::from)
            .or_else(|| field(raw, &["file_path", "absolute_path", "path", "Path", "AbsolutePath", "TargetFile"]));
        let contents = call["content"].as_array().cloned().unwrap_or_default();
        let diff = contents.iter().find(|c| c["type"] == "diff");
        // Named once, when first seen: the feed has drawn it by the next update.
        if !tool.shown {
            (tool.name, tool.input) = named(call, &tool.title, path, diff);
        }
        // What it found or printed, for the result.
        let said: Vec<String> = contents.iter().filter(|c| c["type"] == "content").filter_map(|c| text_of(&c["content"])).collect();
        if !said.is_empty() {
            tool.output = said.join("\n");
        }
        if tool.output.is_empty()
            && let Some(raw_output) = call.get("rawOutput").filter(|v| !v.is_null() && v.as_object().is_none_or(|o| !o.is_empty()))
        {
            tool.output = raw_output
                .as_str()
                .or(raw_output["output"].as_str())
                .map(String::from)
                .unwrap_or_else(|| raw_output.to_string());
        }
    }

    fn show(&mut self, id: &str, out: &mut Output) {
        let Some(tool) = self.tools.get_mut(id) else { return };
        if tool.shown {
            return;
        }
        tool.shown = true;
        let (name, input) = (tool.name.clone(), tool.input.clone());
        out.to_titan.push(delta(json!({"type": "content_block_start", "content_block": {"type": "tool_use", "id": id, "name": name}})));
        out.to_titan.push(self.assistant(json!([{"type": "tool_use", "id": id, "name": name, "input": input}])));
    }

    fn finish(&mut self, id: &str, failed: bool, out: &mut Output) {
        let Some(tool) = self.tools.get_mut(id) else { return };
        if tool.finished {
            return;
        }
        tool.finished = true;
        let content = if !tool.output.is_empty() {
            tool.output.clone()
        } else if failed {
            "Failed".into()
        } else {
            "Done".into()
        };
        out.to_titan.push(self.tool_result(id, &content, failed));
    }

    /// A turn that ended with tool calls never finished: closed, so the
    /// feed doesn't show them running forever.
    fn close_tools(&mut self, out: &mut Output) {
        let mut open: Vec<(usize, String)> = self.tools.iter().filter(|(_, t)| t.shown && !t.finished).map(|(id, t)| (t.order, id.clone())).collect();
        open.sort();
        let failed = self.cancelling;
        for (_, id) in open {
            self.finish(&id, failed, out);
        }
        self.tools.retain(|_, t| !t.finished);
    }

    // MARK: - Writing for Titan

    fn flush_thought(&mut self, out: &mut Output) {
        if self.thought.is_empty() {
            return;
        }
        let thought = std::mem::take(&mut self.thought);
        out.to_titan.push(self.assistant(json!([{"type": "thinking", "thinking": thought}])));
    }

    fn flush(&mut self, out: &mut Output) {
        self.flush_thought(out);
        if self.text.is_empty() {
            return;
        }
        let text = std::mem::take(&mut self.text);
        let mut message = self.assistant(json!([{"type": "text", "text": text}]));
        // The context ring: the agent's count, as Claude's usage.
        if let Some((used, _)) = self.usage {
            message["message"]["usage"] = json!({"input_tokens": used});
        }
        out.to_titan.push(message);
        self.last_text = text;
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

    fn request(&mut self, method: &str, params: Value, kind: Pending) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.pending.insert(id, kind);
        json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
    }
}

// MARK: - Helpers

/// Claude Code's `--mcp-config` as ACP's `mcpServers`: the ones run as a command.
fn servers(config: Option<&str>) -> Vec<Value> {
    let config: Value = config.and_then(|c| serde_json::from_str(c).ok()).unwrap_or_default();
    let pairs = |v: &Value| -> Vec<Value> { v.as_object().into_iter().flatten().map(|(k, v)| json!({"name": k, "value": v})).collect() };
    let all = config["mcpServers"].as_object().into_iter().flatten();
    all.filter(|(_, s)| s["command"].is_string())
        .map(|(name, s)| json!({"name": name, "command": s["command"], "args": s["args"].as_array().cloned().unwrap_or_default(), "env": pairs(&s["env"])}))
        .collect()
}

fn config_option<'a>(result: &'a Value, category: &str) -> Option<&'a Value> {
    result["configOptions"].as_array()?.iter().find(|o| o["id"] == category || o["category"] == category)
}

fn success(id: &str, response: Value) -> Value {
    json!({"type": "control_response", "response": {"subtype": "success", "request_id": id, "response": response}})
}

fn delta(event: Value) -> Value {
    json!({"type": "stream_event", "event": event})
}

/// Titan's message content (Claude's blocks) as an ACP prompt.
pub fn prompt_from(content: &Value) -> Vec<Value> {
    if let Some(text) = content.as_str() {
        return vec![json!({"type": "text", "text": text})];
    }
    content
        .as_array()
        .map(|blocks| {
            blocks
                .iter()
                .filter_map(|block| match block["type"].as_str() {
                    Some("text") => Some(json!({"type": "text", "text": block["text"].as_str().unwrap_or("")})),
                    Some("image") => {
                        let source = &block["source"];
                        let data = source["data"].as_str()?;
                        Some(json!({"type": "image", "data": data, "mimeType": source["media_type"].as_str().unwrap_or("image/png")}))
                    }
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

fn text_of(content: &Value) -> Option<String> {
    match content["type"].as_str() {
        Some("text") => content["text"].as_str().map(String::from),
        Some("resource_link") => content["uri"].as_str().map(String::from),
        Some("resource") => content["resource"]["text"].as_str().map(String::from),
        _ => None,
    }
}

/// The option the person's answer means; None to cancel.
fn option(options: &[Value], allow: bool, always: bool) -> Option<String> {
    let wanted: &[&str] = match (allow, always) {
        (true, true) => &["allow_always", "allow_once"],
        (true, false) => &["allow_once", "allow_always"],
        (false, _) => &["reject_once", "reject_always"],
    };
    wanted.iter().find_map(|kind| options.iter().find(|o| o["kind"] == *kind).and_then(|o| o["optionId"].as_str()).map(String::from))
}

/// A model asked for by id or by name, among the agent's.
fn match_model(wanted: &str, models: &[Value]) -> Option<String> {
    let lower = wanted.to_lowercase();
    let id = |m: &Value| m["modelId"].as_str().map(String::from);
    models
        .iter()
        .find(|m| m["modelId"].as_str().is_some_and(|i| i.to_lowercase() == lower))
        .and_then(id)
        .or_else(|| models.iter().find(|m| m["name"].as_str().is_some_and(|n| n.to_lowercase().contains(&lower))).and_then(id))
        .or_else(|| models.iter().find(|m| m["modelId"].as_str().is_some_and(|i| i.to_lowercase().contains(&lower))).and_then(id))
}

/// Titan's permission mode (Claude Code's flag) as one of the agent's modes.
fn mode_for<'a>(flag: Option<&str>, available: &[&'a str]) -> Option<&'a str> {
    // agy's `auto` and Mistral's `smart-approve` ask before what can't be
    // undone, as Titan's Auto does. Mistral's `auto-approve` asks nothing:
    // only YOLO is that. Each falls back to one that asks more, never less.
    let candidates: &[&str] = match flag {
        Some("acceptEdits") => &["accept-edits", "acceptEdits", "auto_edit", "autoEdit", "default", "ask"],
        Some("plan") => &["plan", "default", "ask"],
        Some("auto") => &["auto", "smart-approve", "accept-edits", "default", "ask"],
        Some("bypassPermissions") => &["yolo", "bypassPermissions", "auto-approve", "auto", "default", "ask"],
        _ => &["default", "ask"],
    };
    candidates.iter().find_map(|c| available.iter().find(|a| *a == c).copied())
}

/// Titan's effort as one of the agent's thinking levels.
fn level_for<'a>(effort: &str, available: &[&'a str]) -> Option<&'a str> {
    let candidates: Vec<&str> = match effort {
        "max" => vec!["max", "xhigh", "high"],
        "xhigh" => vec!["xhigh", "high"],
        other => vec![other],
    };
    candidates.iter().find_map(|c| available.iter().find(|a| *a == c).copied())
}

fn describe(error: &Value) -> String {
    let message = error["message"].as_str().unwrap_or("an error");
    match error["data"]["details"].as_str().or(error["data"]["message"].as_str()).or(error["data"].as_str()) {
        Some(detail) => format!("{message}: {detail}"),
        None => message.to_string(),
    }
}

/// ACP's "sign in first" (-32000), however it is worded.
fn signed_out(error: &Value) -> bool {
    let said = describe(error).to_lowercase();
    said.contains("auth") || said.contains("sign in") || said.contains("signed in")
}

fn sign_in_hint(error: &Value, agent: AcpAgent) -> String {
    let said = describe(error);
    if signed_out(error) {
        return format!("{} isn't signed in. Run `{}` once in a terminal to sign in, then send your message again.", agent.name(), agent.sign_in());
    }
    format!("{} couldn't start a conversation: {said}", agent.name())
}

/// Titan's `--model` aliases that mean Claude, not the agent's own.
pub fn is_claude_model(model: &str) -> bool {
    let m = model.to_lowercase();
    m.contains("claude") || ["opus", "sonnet", "haiku", "fable", "default", "opusplan"].iter().any(|a| m == *a || m.starts_with(&format!("{a}[")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start() -> Start {
        Start { cwd: "/tmp/p".into(), model: Some("low".into()), effort: Some("max".into()), permission_mode: Some("auto".into()), ..Default::default() }
    }

    fn user(text: &str) -> Value {
        json!({"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": text}]}})
    }

    /// What `agy acp` 1.5.14 answered to session/new.
    fn session_new() -> Value {
        json!({"jsonrpc": "2.0", "id": 2, "result": {
            "sessionId": "s1",
            "models": {"availableModels": [
                {"modelId": "gemini-4-hydrogen-high", "name": "Gemini 4 Hydrogen (High)"},
                {"modelId": "gemini-4-hydrogen-low", "name": "Gemini 4 Hydrogen (Low)"}],
                "currentModelId": "gemini-4-hydrogen-high"},
            "modes": {"currentModeId": "default", "availableModes": [{"id": "default"}, {"id": "accept-edits"}, {"id": "auto"}, {"id": "plan"}]},
            "configOptions": [{"id": "thought_level", "category": "thought_level", "currentValue": "high",
                "options": [{"value": "low"}, {"value": "medium"}, {"value": "high"}, {"value": "xhigh"}]}]}})
    }

    fn answered(id: i64) -> Value {
        json!({"jsonrpc": "2.0", "id": id, "result": {}})
    }

    /// What `vibe-acp` 3.2.10 answered to session/new.
    fn mistral_session() -> Value {
        json!({"jsonrpc": "2.0", "id": 2, "result": {
            "sessionId": "m1",
            "modes": {"currentModeId": "accept-edits", "availableModes": [{"id": "ask"}, {"id": "accept-edits"}, {"id": "auto-approve"}]},
            "configOptions": [
                {"id": "mode", "category": "mode", "currentValue": "accept-edits", "options": [{"value": "ask"}]},
                {"id": "model", "category": "model", "currentValue": "mistral-large-4-0", "options": [{"value": "mistral-large-4-0", "name": "Mistral Large 4"}, {"value": "small", "name": "Mistral Small"}]},
                {"id": "thinking", "category": "thought_level", "currentValue": "high", "options": [{"value": "low"}, {"value": "high"}]}]}})
    }

    fn mistral(mode: &str) -> Translator {
        let given = Given { mcp_config: Some(r#"{"mcpServers":{"titan":{"type":"stdio","command":"/bin/titan-mcp","args":["--standalone"],"env":{"A":"b"}},"web":{"url":"http://x"}}}"#.into()), prompt: Some("You are Benji.".into()) };
        let mut t = Translator::new(AcpAgent::Mistral, Start { cwd: "/p".into(), permission_mode: Some(mode.into()), given, ..Default::default() });
        t.start();
        t
    }

    #[test]
    fn mistral_asks_before_it_edits_though_it_starts_not_to() {
        let mut t = mistral("default");
        t.from_titan(&user("hi"));
        let opened = t.from_agent(&answered(1));
        assert_eq!(opened.to_agent[0]["params"]["mcpServers"], json!([{"name": "titan", "command": "/bin/titan-mcp", "args": ["--standalone"], "env": [{"name": "A", "value": "b"}]}]));
        let started = t.from_agent(&mistral_session());
        assert_eq!(methods(&started), ["session/set_mode"], "the message waits for it");
        assert_eq!(started.to_agent[0]["params"]["modeId"], "ask");
        assert_eq!(started.to_titan[0]["model"], "mistral-large-4-0");
        let prompt = t.from_agent(&answered(3));
        let said: Vec<&str> = prompt.to_agent[0]["params"]["prompt"].as_array().unwrap().iter().filter_map(|b| b["text"].as_str()).collect();
        assert_eq!(said, ["You are Benji.", "hi"], "it takes no system prompt");
        assert_eq!(prompt.to_titan[0]["message"]["content"][0]["text"], "hi", "the person's words are shown alone");

        let mut refused = mistral("default");
        refused.from_titan(&user("hi"));
        refused.from_agent(&answered(1));
        refused.from_agent(&mistral_session());
        let out = refused.from_agent(&json!({"jsonrpc": "2.0", "id": 3, "error": {"code": -32603, "message": "no"}}));
        assert!(out.finished && out.to_agent.is_empty(), "nothing runs in a mode that asks less");
    }

    #[test]
    fn a_resumed_conversation_is_told_once_asked_for() {
        for history in [true, false] {
            let mut t = mistral("default");
            t.start.resume = Some("m1".into());
            t.start.history = history;
            assert_eq!(methods(&t.from_agent(&answered(1))), ["session/load"]);
            let mut said = |kind: &str, text: &str| t.from_agent(&json!({"jsonrpc": "2.0", "method": "session/update", "params": {"update": {"sessionUpdate": kind, "content": {"type": "text", "text": text}}}}));
            said("user_message_chunk", "You are Benji.");
            said("user_message_chunk", "hi");
            said("agent_message_chunk", "Hel");
            said("agent_message_chunk", "lo");
            said("tool_call", "");
            said("agent_message_chunk", "Done");
            let opened = t.from_agent(&mistral_session());
            let told = opened.to_titan.iter().find(|m| m["subtype"] == HISTORY).map(|m| m["messages"].clone());
            assert_eq!(told, history.then(|| json!([[true, "hi"], [false, "Hello"], [false, "Done"]])));
            let init = opened.to_titan.iter().find(|m| m["subtype"] == "init").unwrap();
            assert_eq!(init["models"][1], json!({"id": "small", "name": "Mistral Small"}));
        }
    }

    #[test]
    fn a_mode_falls_back_to_one_that_asks_more() {
        let mistral = ["ask", "accept-edits", "auto-approve"];
        assert_eq!(mode_for(Some("default"), &mistral), Some("ask"));
        assert_eq!(mode_for(Some("auto"), &mistral), Some("accept-edits"));
        assert_eq!(mode_for(Some("auto"), &["ask", "smart-approve", "auto-approve"]), Some("smart-approve"));
        assert_eq!(mode_for(Some("bypassPermissions"), &mistral), Some("auto-approve"));
        assert_eq!(mode_for(Some("default"), &["auto-approve"]), None);
    }

    #[test]
    fn signing_in_happens_in_the_browser_once() {
        let mut t = mistral("default");
        t.from_titan(&user("hi"));
        t.from_agent(&json!({"jsonrpc": "2.0", "id": 1, "result": {"authMethods": [{"id": "browser-auth"}]}}));
        let signed_out = |id: i64| json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32000, "message": "Sign in to Mistral to continue.", "data": null}});
        let asked = t.from_agent(&signed_out(2));
        assert_eq!((methods(&asked), asked.finished), (vec!["authenticate".to_string()], false));
        assert_eq!(asked.to_agent[0]["params"]["methodId"], "browser-auth");
        assert_eq!(methods(&t.from_agent(&answered(3))), ["session/new"]);
        let still = t.from_agent(&signed_out(4));
        assert!(still.finished && still.to_agent.is_empty(), "not asked over and over");
    }

    fn methods(out: &Output) -> Vec<String> {
        out.to_agent.iter().filter_map(|m| m["method"].as_str().map(String::from)).collect()
    }

    #[test]
    fn a_whole_turn() {
        let mut t = Translator::new(AcpAgent::Antigravity, start());
        let first = t.start();
        assert_eq!(methods(&first), ["initialize"]);
        assert_eq!(first.to_agent[0]["params"]["clientCapabilities"]["terminal"], false);

        // Titan's initialize waits for the agent's commands; its message for the session.
        let init = t.from_titan(&json!({"type": "control_request", "request_id": "titan-init", "request": {"subtype": "initialize"}}));
        assert!(init.to_titan.is_empty());
        assert!(t.from_titan(&user("hi")).to_agent.is_empty(), "nothing goes before there's a session");

        let started = t.from_agent(&json!({"jsonrpc": "2.0", "id": 1, "result": {"protocolVersion": 1}}));
        assert_eq!(methods(&started), ["session/new"]);
        assert_eq!(started.to_agent[0]["params"]["cwd"], "/tmp/p");

        let session = t.from_agent(&session_new());
        assert_eq!(methods(&session), ["session/set_model", "session/set_mode", "session/set_config_option"]);
        assert_eq!(session.to_agent[0]["params"]["modelId"], "gemini-4-hydrogen-low");
        assert_eq!(session.to_agent[1]["params"]["modeId"], "auto");
        assert_eq!(session.to_agent[2]["params"]["value"], "xhigh");
        assert_eq!(session.to_titan[0]["subtype"], "init");
        assert_eq!(session.to_titan[0]["model"], "gemini-4-hydrogen-low");
        assert!(t.from_agent(&answered(3)).to_agent.is_empty() && t.from_agent(&answered(4)).to_agent.is_empty(), "no prompt before every setting is in");
        let settled = t.from_agent(&answered(5));
        assert_eq!(settled.to_agent[0]["params"]["prompt"][0]["text"], "hi");
        assert_eq!(settled.to_titan[0]["isReplay"], true, "the message is echoed as it is taken in");

        let commands = t.from_agent(&json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s1", "update": {
            "sessionUpdate": "available_commands_update", "availableCommands": [{"name": "goal", "description": "Run until done"}]}}}));
        assert_eq!(commands.to_titan[0]["response"]["request_id"], "titan-init");
        assert_eq!(commands.to_titan[0]["response"]["response"]["commands"][0]["name"], "goal");

        t.from_agent(&json!({"jsonrpc": "2.0", "method": "session/update", "params": {"update": {"sessionUpdate": "usage_update", "used": 1200, "size": 1048576}}}));
        let chunk = |text: &str, kind: &str| json!({"jsonrpc": "2.0", "method": "session/update", "params": {"update": {"sessionUpdate": kind, "content": {"type": "text", "text": text}}}});
        let thought = t.from_agent(&chunk("hmm", "agent_thought_chunk"));
        assert_eq!(thought.to_titan[0]["event"]["content_block"]["type"], "thinking");
        let said = t.from_agent(&chunk("Hel", "agent_message_chunk"));
        assert_eq!(said.to_titan[0]["message"]["content"][0]["thinking"], "hmm", "the thought lands before the text starts");
        assert_eq!(said.to_titan[2]["event"]["delta"]["text"], "Hel");
        t.from_agent(&chunk("lo", "agent_message_chunk"));

        // A command, asked about, allowed always.
        let asked = t.from_agent(&json!({"jsonrpc": "2.0", "id": 7, "method": "session/request_permission", "params": {
            "toolCall": {"toolCallId": "c1", "kind": "execute", "title": "List files", "rawInput": {"command": "ls"}},
            "options": [{"optionId": "a1", "kind": "allow_once"}, {"optionId": "a2", "kind": "allow_always"}, {"optionId": "r", "kind": "reject_once"}]}}));
        assert_eq!(asked.to_titan[0]["message"]["content"][0]["text"], "Hello", "the text so far lands before the tool");
        let request = asked.to_titan.iter().find(|m| m["type"] == "control_request").unwrap();
        assert_eq!(request["request"]["tool_name"], "Bash");
        assert_eq!(request["request"]["input"]["command"], "ls");
        let id = request["request_id"].as_str().unwrap();
        let answer = t.from_titan(&json!({"type": "control_response", "response": {"request_id": id, "response": {"behavior": "allow", "updatedPermissions": [{}]}}}));
        assert_eq!(answer.to_agent[0]["id"], 7);
        assert_eq!(answer.to_agent[0]["result"]["outcome"]["optionId"], "a2");

        let done = t.from_agent(&json!({"jsonrpc": "2.0", "method": "session/update", "params": {"update": {
            "sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed", "content": [{"type": "content", "content": {"type": "text", "text": "a.txt"}}]}}}));
        assert_eq!(done.to_titan[0]["message"]["content"][0]["content"], "a.txt");

        let end = t.from_agent(&json!({"jsonrpc": "2.0", "id": 6, "result": {"stopReason": "end_turn"}}));
        let result = end.to_titan.last().unwrap();
        assert_eq!(result["type"], "result");
        assert_eq!(result["subtype"], "success");
        assert_eq!(result["result"], "Hello");
        assert_eq!(result["modelUsage"]["gemini-4-hydrogen-low"]["contextWindow"], 1048576);
    }

    /// What agy 1.5.14 sent for an edit and a command.
    #[test]
    fn agys_own_tool_inputs() {
        let mut t = Translator::new(AcpAgent::Antigravity, Start { cwd: "/p".into(), ..Default::default() });
        t.start();
        t.from_agent(&json!({"jsonrpc": "2.0", "id": 1, "result": {}}));
        t.from_agent(&json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "s"}}));
        let tool = |u: Value| json!({"jsonrpc": "2.0", "method": "session/update", "params": {"update": u}});
        let edit = t.from_agent(&tool(json!({"sessionUpdate": "tool_call", "toolCallId": "e", "status": "in_progress", "kind": "edit",
            "title": "File ../../p/notes.txt", "locations": [{"path": "/p/notes.txt"}],
            "rawInput": {"Path": "/p/notes.txt", "Replacement": "new line", "Target": "old line"}})));
        let input = &edit.to_titan[1]["message"]["content"][0]["input"];
        assert_eq!(edit.to_titan[1]["message"]["content"][0]["name"], "Edit");
        assert_eq!((input["file_path"].as_str(), input["old_string"].as_str(), input["new_string"].as_str()), (Some("/p/notes.txt"), Some("old line"), Some("new line")));
        let done = t.from_agent(&tool(json!({"sessionUpdate": "tool_call_update", "toolCallId": "e", "status": "completed", "kind": "edit", "rawOutput": {}})));
        assert_eq!(done.to_titan[0]["message"]["content"][0]["content"], "Done", "an empty rawOutput says nothing");
        let run = t.from_agent(&tool(json!({"sessionUpdate": "tool_call", "toolCallId": "r", "status": "in_progress", "kind": "execute", "title": "wc -l notes.txt",
            "rawInput": {"CommandLine": "wc -l notes.txt", "WaitMsBeforeAsync": 5000, "toolSummary": "Count lines in notes.txt"}})));
        let input = &run.to_titan[1]["message"]["content"][0]["input"];
        assert_eq!((input["command"].as_str(), input["description"].as_str()), (Some("wc -l notes.txt"), Some("Count lines in notes.txt")));
        let ran = t.from_agent(&tool(json!({"sessionUpdate": "tool_call_update", "toolCallId": "r", "status": "completed", "kind": "execute",
            "rawOutput": {"output": "Command output:\n 1 notes.txt", "exit_code": 0}})));
        assert_eq!(ran.to_titan[0]["message"]["content"][0]["content"], "Command output:\n 1 notes.txt");
    }

    #[test]
    fn interrupting_cancels_questions() {
        let mut t = Translator::new(AcpAgent::Antigravity, Start { cwd: "/p".into(), ..Default::default() });
        t.start();
        t.from_titan(&user("go"));
        t.from_agent(&json!({"jsonrpc": "2.0", "id": 1, "result": {}}));
        t.from_agent(&json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "s"}}));
        t.from_agent(&json!({"jsonrpc": "2.0", "id": 9, "method": "session/request_permission", "params": {"toolCall": {"toolCallId": "c", "kind": "edit"}, "options": []}}));
        let out = t.from_titan(&json!({"type": "control_request", "request_id": "i", "request": {"subtype": "interrupt"}}));
        assert_eq!(methods(&out), ["session/cancel"]);
        assert_eq!(out.to_agent[1]["result"]["outcome"]["outcome"], "cancelled");
        assert!(out.to_titan.iter().any(|m| m["type"] == "control_cancel_request"));
        let end = t.from_agent(&json!({"jsonrpc": "2.0", "id": 3, "result": {"stopReason": "cancelled"}}));
        assert_eq!(end.to_titan.iter().find(|m| m["type"] == "user").unwrap()["message"]["content"][0]["is_error"], true, "the open tool closes as failed");
    }

    #[test]
    fn a_lost_conversation_starts_anew_and_sign_in_is_said() {
        let mut t = Translator::new(AcpAgent::Antigravity, Start { cwd: "/p".into(), resume: Some("old".into()), ..Default::default() });
        t.start();
        let load = t.from_agent(&json!({"jsonrpc": "2.0", "id": 1, "result": {}}));
        assert_eq!(methods(&load), ["session/load"]);
        // History replayed while loading is not news.
        let replay = t.from_agent(&json!({"jsonrpc": "2.0", "method": "session/update", "params": {"update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "old"}}}}));
        assert!(replay.to_titan.is_empty());
        let gone = t.from_agent(&json!({"jsonrpc": "2.0", "id": 2, "error": {"code": -32000, "message": "not found"}}));
        assert_eq!(methods(&gone), ["session/new"]);
        assert!(!gone.finished);

        let mut s = Translator::new(AcpAgent::Antigravity, Start { cwd: "/p".into(), ..Default::default() });
        s.start();
        s.from_agent(&json!({"jsonrpc": "2.0", "id": 1, "result": {}}));
        let refused = s.from_agent(&json!({"jsonrpc": "2.0", "id": 2, "error": {"code": -32000, "message": "Authentication required"}}));
        assert!(refused.finished);
        assert!(refused.to_titan[0]["message"]["content"][0]["text"].as_str().unwrap().contains("isn't signed in"));
    }

    #[test]
    fn modes_levels_and_arguments() {
        assert_eq!(mode_for(Some("manual"), &["default", "auto"]), Some("default"));
        assert_eq!(mode_for(Some("bypassPermissions"), &["default", "auto"]), Some("auto"));
        assert_eq!(level_for("medium", &["low", "medium"]), Some("medium"));
        assert_eq!(level_for("max", &["low", "xhigh"]), Some("xhigh"));
        assert_eq!(match_model("Neon", &[json!({"modelId": "gemini-4-neon", "name": "Gemini 4 Neon"})]).as_deref(), Some("gemini-4-neon"));
        assert!(is_claude_model("opus") && is_claude_model("claude-opus-5-5") && !is_claude_model("gemini-4-neon"));
        assert_eq!(
            bridge_arguments(AcpAgent::Antigravity, "/x/agy", Some("r1"), None, Some("high"), "auto", &Given::default()),
            ["--acp-bridge", "--agent", "antigravity", "--command", "/x/agy", "--permission-mode", "auto", "--resume", "r1", "--effort", "high"]
        );
        assert_eq!(AcpAgent::parse("antigravity"), Some(AcpAgent::Antigravity));
    }
}
