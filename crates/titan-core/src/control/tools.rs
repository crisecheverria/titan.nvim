//! Claude's tools on Titan (Swift's `BrowserTools`): an MCP server named
//! `titan`, a stdio helper (`titan-mcp`, Swift's `titan-ptyd --browser-mcp`)
//! that Claude starts with each session and that hands every call to Titan
//! over `browser.sock`, one JSON line in (`agent`, `tool`, `arguments`), one
//! MCP tool result back (`content`, `isError`).
//!
//! The helper knows its conversation by a key (the Claude pane's key, as
//! TITAN_PANE gives it), which survives Titan restarting.

use std::path::Path;

use serde_json::{Value, json};

use super::peer::SocketPeer;

/// The server's name in Claude Code: tools are `mcp__titan__*`.
pub const SERVER_NAME: &str = "titan";

/// An MCP tool result saying only `text`.
pub fn result(text: impl Into<String>, is_error: bool) -> Value {
    json!({"content": [{"type": "text", "text": text.into()}], "isError": is_error})
}

/// Which tool families a conversation's helper offers (its flags).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Offer {
    /// `--pane`: the pane titan_do acts beside.
    pub pane: Option<String>,
    /// `--control`: Titan's control socket, for titan_do.
    pub control: Option<String>,
    /// `--no-session-tools` when false.
    pub session_tools: bool,
    /// `--workers`: worker_* (orchestration on, and not a worker).
    pub workers: bool,
    /// `--space`: a Space's sandboxed agent: worker_ and space_ tools only.
    pub space: bool,
    /// `--workers-only`: a solo Space's agent: worker_ tools only.
    pub workers_only: bool,
    /// `--standalone`: a session no Titan window hosts (Benji's):
    /// the manual and session tools only, answered by the helper itself.
    pub standalone: bool,
    /// `--lean`: a lean pane, which may switch itself to full
    /// (`profile::FULL_TOOLS_TOOL`).
    pub lean: bool,
    /// `--reminders`: the reminder_* tools, which Benji answers.
    pub reminders: bool,
    /// `--documents`: the document_* tools, which the helper answers.
    pub documents: bool,
    /// `--memory`: Benji's memory_* tools, which the helper answers, for a
    /// Claude chat the person shares Benji's memory with.
    pub memory: bool,
}

impl Offer {
    pub fn arguments(&self, agent: &str, socket: &Path) -> Vec<String> {
        let mut args = vec!["--agent".into(), agent.into(), "--socket".into(), socket.to_string_lossy().into_owned()];
        if self.space {
            args.push("--space".into());
        }
        if self.workers_only {
            args.push("--workers-only".into());
        }
        if let Some(pane) = &self.pane {
            args.extend(["--pane".into(), pane.clone()]);
        }
        if let Some(control) = &self.control {
            args.extend(["--control".into(), control.clone()]);
        }
        let flags = [
            (!self.session_tools, "--no-session-tools"),
            (self.workers, "--workers"),
            (self.standalone, "--standalone"),
            (self.lean, "--lean"),
            (self.reminders, "--reminders"),
            (self.documents, "--documents"),
            (self.memory, "--memory"),
        ];
        args.extend(flags.into_iter().filter(|(on, _)| *on).map(|(_, flag)| flag.to_string()));
        args
    }

    pub fn parse(arguments: &[String]) -> (String, String, Self) {
        let value = |flag: &str| arguments.iter().position(|a| a == flag).and_then(|i| arguments.get(i + 1)).cloned();
        let has = |flag: &str| arguments.iter().any(|a| a == flag);
        let offer = Self {
            pane: value("--pane"),
            control: value("--control"),
            session_tools: !has("--no-session-tools"),
            workers: has("--workers"),
            space: has("--space"),
            workers_only: has("--workers-only"),
            standalone: has("--standalone"),
            lean: has("--lean"),
            reminders: has("--reminders"),
            documents: has("--documents"),
            memory: has("--memory"),
        };
        (value("--agent").unwrap_or_default(), value("--socket").unwrap_or_default(), offer)
    }
}

/// The `--mcp-config` for one conversation.
pub fn mcp_config(agent: &str, helper: &Path, socket: &Path, offer: &Offer) -> String {
    json!({"mcpServers": {SERVER_NAME: {"type": "stdio", "command": helper.to_string_lossy(), "args": offer.arguments(agent, socket)}}})
        .to_string()
}

/// Tools that only look, allowed without asking (`--allowedTools`); the
/// rest ask like any tool.
pub fn read_only() -> Vec<String> {
    [
        "browser_snapshot",
        "browser_screenshot",
        "browser_console",
        "titan_actions",
        "titan_panes",
        super::wire::SCREENSHOT,
        crate::manual::TOOL,
        crate::terminal_tool::READ_TOOL,
        // Reading the editor, and reloading it: a buffer with unsaved
        // edits is never reloaded, so nothing is lost. editor_open asks.
        crate::terminal_tool::EDITOR_STATE,
        crate::terminal_tool::EDITOR_READ,
        crate::terminal_tool::EDITOR_RELOAD,
        // A picture of the window Benji sits on: Benji itself asks the
        // person before each one, in every permission mode.
        crate::terminal_tool::LOOK_TOOL,
        // Restarts the same conversation with more tools: nothing is lost.
        crate::profile::FULL_TOOLS_TOOL,
    ]
        .iter()
        .chain(crate::session_tools::READ_ONLY)
        .chain(crate::reminder_tool::READ_ONLY)
        .chain(crate::document_tool::READ_ONLY)
        .chain(crate::workers::READ_ONLY)
        .map(|t| format!("mcp__{SERVER_NAME}__{t}"))
        .collect()
}

/// What Claude is told about the browser tools.
pub const BROWSER_PROMPT: &str = "To look at or test a web page, including a local dev server, use the \
mcp__titan__browser_* tools: they drive a browser pane beside this conversation that the user watches. \
Prefer them to an external browser or curl for anything visual or interactive. \
browser_snapshot gives the page as text with refs ([e12]) that browser_click and browser_type take. \
Before starting a dev server, take a browser_snapshot: if the pane already shows a local page, \
its server is running, often in one of the user's own panes, so use that URL instead of starting another. \
The browser pane never signs in to anything but a local server: sign-in pages and password fields \
aren't shown, the pane offers the user a button to open them in their own browser, and nothing it \
stores is kept after Titan quits. When a site needs the user signed in, tell them, and don't ask \
for their password.";

/// The browser tools, as MCP's `tools/list` describes them. Titan answers
/// them on `browser.sock`; the browser pane itself is Step 6.
pub fn browser_tools() -> Vec<Value> {
    let r#ref = json!({"type": "string", "description": "An element's ref from the latest browser_snapshot, like e12."});
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        let mut schema = json!({"type": "object", "properties": properties});
        if !required.is_empty() {
            schema["required"] = json!(required);
        }
        json!({"name": name, "description": description, "inputSchema": schema})
    };
    vec![
        tool("browser_navigate",
            "Open a URL in the browser pane beside this conversation (opening the pane if needed) and wait for it to load. Takes a full URL, a host like localhost:3000, or a file path. Returns the page as a snapshot.",
            json!({"url": {"type": "string", "description": "Where to go."}}), &["url"]),
        tool("browser_history", "Go back, forward, or reload the page, then return a snapshot.",
            json!({"action": {"type": "string", "enum": ["back", "forward", "reload"]}}), &["action"]),
        tool("browser_snapshot",
            "The page as text: headings, text, and every link, button and field with a ref ([e12]) for browser_click and browser_type, then each visible iframe, whose refs look like [f2e7]. Refs change with each snapshot.",
            json!({}), &[]),
        tool("browser_click", "Click an element by its ref, wait for what it causes, and return a snapshot.",
            json!({"ref": r#ref}), &["ref"]),
        tool("browser_type",
            "Type into a field by its ref, replacing what is there; for a select, choose the option with this text or value. With submit, press Enter (submit its form) afterwards.",
            json!({"ref": r#ref, "text": {"type": "string", "description": "What to type."},
                   "submit": {"type": "boolean", "description": "Press Enter afterwards. Default false."}}), &["ref", "text"]),
        tool("browser_screenshot", "A picture of what the pane shows now: the visible part of the page, or with full all of it.",
            json!({"full": {"type": "boolean", "description": "The whole page, not only what is on screen. Default false."}}), &[]),
        tool("browser_evaluate",
            "Run JavaScript in the page, as the body of an async function: use `return` for a value (JSON-serialisable) and `await` freely. For reading state the snapshot does not show.",
            json!({"script": {"type": "string", "description": "The function body."}}), &["script"]),
        tool("browser_console",
            "Console messages, errors and failed requests the page logged since the last call (or all kept, with all).",
            json!({"all": {"type": "boolean", "description": "Everything kept, not only what is new."}}), &[]),
    ]
}

/// The browser actions that only look.
pub const LOOKS_ONLY: &[&str] = &["browser_snapshot", "browser_screenshot", "browser_console"];

/// Why `peer` may not drive the tools keyed `agent`, or none when it may. A
/// person's own script may drive any; an agent only those of a pane it was
/// started in (`SocketPeer::agent_panes`), so one conversation can't drive
/// another's, and an agent started outside Titan none.
pub fn refusal(agent: &str, peer: &SocketPeer) -> Option<String> {
    if !peer.is_agent() || peer.agent_panes.iter().any(|p| p == agent) {
        return None;
    }
    if peer.agent_panes.is_empty() {
        return Some(
            "Titan's tools are for agents running in a Titan pane, and this one wasn't started in one. \
             Start it in a Titan shell to use the browser beside it."
                .into(),
        );
    }
    Some(
        "those tools belong to another pane's agent; you may use only the ones of the pane you run in, \
         which titan browser picks by itself."
            .into(),
    )
}

/// `titan browser`'s tools, as `titan actions` lists them: the MCP tools
/// without `browser_`, their arguments as name=value.
pub fn command_list() -> String {
    let rows: Vec<(String, String)> = browser_tools()
        .iter()
        .map(|tool| {
            let name = tool["name"].as_str().unwrap_or("").trim_start_matches("browser_").to_string();
            let schema = &tool["inputSchema"];
            let required: Vec<&str> = schema["required"].as_array().map(|r| r.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
            let mut keys: Vec<&String> = schema["properties"].as_object().map(|p| p.keys().collect()).unwrap_or_default();
            keys.sort_by_key(|k| (!required.contains(&k.as_str()), (*k).clone()));
            let mut usage: Vec<String> = keys
                .iter()
                .map(|k| {
                    let property = &schema["properties"][k.as_str()];
                    let placeholder = if let Some(choices) = property["enum"].as_array() {
                        choices.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("|")
                    } else if property["type"] == "boolean" {
                        "true".into()
                    } else if *k == "script" {
                        "JS|-".into()
                    } else {
                        k.to_uppercase()
                    };
                    if required.contains(&k.as_str()) { format!("{k}={placeholder}") } else { format!("[{k}={placeholder}]") }
                })
                .collect();
            if name == "screenshot" {
                usage.push("[out=FILE]".into());
            }
            let description = tool["description"].as_str().unwrap_or("");
            let first = description.split('.').next().unwrap_or(description).replace("browser_", "");
            (std::iter::once(name).chain(usage).collect::<Vec<_>>().join(" "), first)
        })
        .collect();
    let width = rows.iter().map(|r| r.0.chars().count()).max().unwrap_or(0);
    rows.iter().map(|(a, b)| format!("{a:<w$}{b}", w = width + 3)).collect::<Vec<_>>().join("\n")
}

/// `titan browser`'s name=value words as the tool's arguments, typed as its
/// schema says, or what is wrong with them.
pub fn browser_arguments(tool: &str, given: &std::collections::BTreeMap<String, String>) -> Result<Value, String> {
    let short = tool.trim_start_matches("browser_");
    let tools = browser_tools();
    let Some(definition) = tools.iter().find(|t| t["name"] == tool) else {
        return Err(format!("{short} isn't a browser tool; titan browser help lists them"));
    };
    let schema = &definition["inputSchema"];
    let properties = schema["properties"].as_object().cloned().unwrap_or_default();
    let mut result = serde_json::Map::new();
    for (name, value) in given {
        let Some(property) = properties.get(name) else {
            let mut takes: Vec<String> = properties.keys().map(|k| format!("{k}=")).collect();
            takes.sort();
            return Err(format!("{name}= isn't an argument of {short}; it takes {}", if takes.is_empty() { "none".into() } else { takes.join(", ") }));
        };
        if property["type"] == "boolean" {
            let on = match value.to_lowercase().as_str() {
                "true" | "1" | "yes" => true,
                "false" | "0" | "no" => false,
                _ => return Err(format!("{name}= is true or false")),
            };
            result.insert(name.clone(), json!(on));
        } else {
            if let Some(choices) = property["enum"].as_array()
                && !choices.iter().any(|c| c == value.as_str())
            {
                return Err(format!("{name}= is one of {}", choices.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")));
            }
            result.insert(name.clone(), json!(value));
        }
    }
    if let Some(missing) = schema["required"].as_array().and_then(|r| r.iter().filter_map(Value::as_str).find(|k| !result.contains_key(*k))) {
        return Err(format!("{short} needs {missing}="));
    }
    Ok(Value::Object(result))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_config_round_trips_its_flags() {
        let offer = Offer { pane: Some("p1".into()), control: Some("/s/control.sock".into()), session_tools: false, workers: true, reminders: true, documents: true, ..Default::default() };
        let config: Value = serde_json::from_str(&mcp_config("p1", Path::new("/bin/titan-mcp"), Path::new("/s/browser.sock"), &offer)).unwrap();
        let server = &config["mcpServers"]["titan"];
        assert_eq!(server["command"], "/bin/titan-mcp");
        let args: Vec<String> = serde_json::from_value(server["args"].clone()).unwrap();
        let (agent, socket, parsed) = Offer::parse(&args);
        assert_eq!((agent.as_str(), socket.as_str()), ("p1", "/s/browser.sock"));
        assert_eq!(parsed, offer);
    }

    #[test]
    fn only_an_agents_own_pane() {
        let person = SocketPeer { uid: 1, pid: 2, ..Default::default() };
        assert_eq!(refusal("p1", &person), None);
        let mine = SocketPeer { agent: Some(3), agent_name: Some("claude".into()), agent_panes: vec!["p1".into()], ..person.clone() };
        assert_eq!(refusal("p1", &mine), None);
        assert!(refusal("p2", &mine).unwrap().contains("another pane's agent"));
        let outside = SocketPeer { agent: Some(3), agent_name: Some("claude".into()), ..person };
        assert!(refusal("p1", &outside).unwrap().contains("wasn't started in one"));
    }

    #[test]
    fn types_command_arguments() {
        let given = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        assert_eq!(browser_arguments("browser_type", &given(&[("ref", "e1"), ("text", "hi"), ("submit", "yes")])).unwrap()["submit"], true);
        assert!(browser_arguments("browser_type", &given(&[("ref", "e1")])).unwrap_err().contains("needs text="));
        assert!(browser_arguments("browser_history", &given(&[("action", "sideways")])).is_err());
        assert!(command_list().contains("navigate url=URL"));
    }
}
