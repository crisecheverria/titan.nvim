//! An agent's tool calls, named as Claude Code names its own: what decides
//! by a tool's name (`chrome::weigh`, YOLO's own yes) then knows them.

use serde_json::{Value, json};

/// Claude Code's names, given by what kind of tool it is.
const KNOWN: [&str; 6] = ["Bash", "Edit", "Write", "Read", "Grep", "WebFetch"];

/// A call as one of Claude Code's tools, with its inputs, where its kind
/// matches one; else by its own title.
pub(super) fn named(call: &Value, title: &str, path: Option<String>, diff: Option<&Value>) -> (String, Value) {
    if let Some(mcp) = mcp_call(call) {
        return mcp;
    }
    let raw = &call["rawInput"];
    let or_title = |said: Option<String>| said.unwrap_or_else(|| title.to_string());
    let command = field(raw, &["command", "CommandLine", "cmd"])
        .or_else(|| raw["command"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")));
    match (call["kind"].as_str().unwrap_or(""), command) {
        // agy says what it is for in toolSummary.
        ("execute", Some(command)) => ("Bash".into(), json!({"command": command, "description": or_title(field(raw, &["description", "toolSummary"]))})),
        ("edit", _) => edited(raw, or_title(diff.and_then(|d| d["path"].as_str()).map(String::from).or(path)), diff),
        ("read", _) => ("Read".into(), json!({"file_path": or_title(path)})),
        ("search", _) => ("Grep".into(), json!({"pattern": or_title(field(raw, &["pattern", "query"])), "path": path.unwrap_or_default()})),
        ("fetch", _) => ("WebFetch".into(), json!({"url": or_title(field(raw, &["url"]))})),
        (kind, _) => {
            let name = match title {
                "" if kind.is_empty() => "Tool".into(),
                "" => capitalized(kind),
                // Marked, so a title can't pass for a tool YOLO answers for.
                title if is_known(title) => format!("Its own {title}"),
                title => title.to_string(),
            };
            (name, if raw.is_object() { raw.clone() } else { json!({}) })
        }
    }
}

/// An edit of `file`: from its diff, else (agy sends that later) from the
/// agent's own words for the change.
fn edited(raw: &Value, file: String, diff: Option<&Value>) -> (String, Value) {
    let text = |key: &str| diff.and_then(|d| d[key].as_str()).map(String::from);
    let (old, new) = match text("newText") {
        Some(new) => (text("oldText"), Some(new)),
        None => (field(raw, &["old_string", "Target", "TargetContent"]), field(raw, &["new_string", "Replacement", "ReplacementContent"])),
    };
    let old = old.filter(|o| !o.is_empty());
    let whole = if diff.is_some_and(|d| d["newText"].is_string()) { new.clone() } else { field(raw, &["content", "CodeContent", "Content"]) };
    match (old, new, whole) {
        (Some(old), Some(new), _) => ("Edit".into(), json!({"file_path": file, "old_string": old, "new_string": new})),
        (_, _, Some(content)) => ("Write".into(), json!({"file_path": file, "content": content})),
        _ => ("Edit".into(), json!({"file_path": file})),
    }
}

/// Whether `tool`, as the bridge names it, is one Titan knows the reach of:
/// a kind of its own above, or Titan's own server's.
pub fn is_known(tool: &str) -> bool {
    KNOWN.contains(&tool) || tool.starts_with("mcp__titan__")
}

/// A call to an MCP server's tool, named as Claude Code names it, so what
/// decides by that name (`chrome::weigh`) knows it: agy says server and tool
/// in the input and calls it a command; Mistral names it `server_tool`,
/// which only Titan's own server's can be told from.
fn mcp_call(call: &Value) -> Option<(String, Value)> {
    let raw = &call["rawInput"];
    if let (Some(server), Some(tool)) = (raw["ServerName"].as_str(), raw["ToolName"].as_str()) {
        return Some((format!("mcp__{server}__{tool}"), raw["Arguments"].clone()));
    }
    let tool = call["_meta"]["tool_name"].as_str()?.strip_prefix("titan_")?;
    Some((format!("mcp__titan__{tool}"), if raw.is_object() { raw.clone() } else { json!({}) }))
}

/// The first of these keys that holds text: agents name the same input
/// differently (`file_path`, agy's `Path`).
pub(super) fn field(raw: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|k| raw[*k].as_str()).map(String::from)
}

fn capitalized(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_mcp_call_is_named_as_claude_code_names_it() {
        let named = |call: Value| named(&call, call["title"].as_str().unwrap_or(""), None, None);
        // What agy 1.5.30 sent: a server's tool, as a command.
        let (name, input) = named(json!({"kind": "execute", "title": "MCP Tool click", "rawInput": {"ServerName": "chrome-devtools", "ToolName": "click", "Arguments": {"uid": "1"}}}));
        assert_eq!((name.as_str(), &input), ("mcp__chrome-devtools__click", &json!({"uid": "1"})));
        assert_eq!(crate::chrome::weigh(&name, &input), Some(crate::chrome::Weight::Acts));
        assert_eq!(named(json!({"kind": "other", "title": "Manual", "_meta": {"tool_name": "titan_titan_manual"}, "rawInput": {}})).0, "mcp__titan__titan_manual");
        for (title, kind) in [("Bash", "other"), ("mcp__titan__terminal_run", "other"), ("Open a page", "execute")] {
            assert!(!is_known(&named(json!({"kind": kind, "title": title})).0), "{title} can't pass for one Titan knows");
        }
    }
}
