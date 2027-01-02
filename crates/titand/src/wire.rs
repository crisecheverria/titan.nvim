//! What titand says about a session: its feed items and status as JSON,
//! and the lines that bring a viewer from what it was last sent to the
//! session as it is now.
//!
//! A viewer gets `reset` (the whole feed) first, then only what changed:
//! `append` (new items), `update` (items changed in place), `stream` (text
//! added to the reply arriving), `stream_set` (that text replaced) and
//! `status`. Each line names its `session` and carries `t`, titand's clock
//! in milliseconds, so a viewer can tell how late it draws.

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use titan_core::feed::{Attachment, Detail, FeedItem, ItemKind, Question};
use titan_core::session::{AgentSession, AgentState};

pub fn now_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64() * 1000.).unwrap_or(0.)
}

/// AskUserQuestion's questions, for a viewer to put to the person: what
/// each asks, whether several options may be picked, and the options.
pub fn questions(questions: &[Question]) -> Value {
    let one = |q: &Question| {
        let options: Vec<Value> = q.options.iter().map(|o| json!({ "label": o.label, "description": o.description })).collect();
        json!({ "question": q.question, "header": q.header, "multi": q.multi_select, "options": options })
    };
    Value::Array(questions.iter().map(one).collect())
}

/// The files a message carries (`attachments`, paths dropped on the
/// prompt): pictures as pictures, the rest as paths Claude reads.
pub fn attachments(c: &Value) -> Vec<Attachment> {
    c["attachments"].as_array().map(|a| a.iter().filter_map(Value::as_str).map(titan_core::feed::attach_path).collect()).unwrap_or_default()
}

pub fn item(item: &FeedItem) -> Value {
    let mut v = json!({ "id": item.id, "rev": item.rev });
    let o = v.as_object_mut().expect("an object");
    let (kind, fields): (&str, Value) = match &item.kind {
        ItemKind::User(t) => ("user", json!({ "text": t })),
        ItemKind::Assistant(t) => ("assistant", json!({ "text": t })),
        ItemKind::Thinking(t) => ("thinking", json!({ "text": t })),
        ItemKind::Tool { id, name, summary } => ("tool", json!({ "tool_id": id, "name": name, "summary": summary })),
        ItemKind::ToolResult { tool_id, text, is_error } => ("tool_result", json!({ "tool_id": tool_id, "text": text, "is_error": is_error })),
        ItemKind::Notice(t) => ("notice", json!({ "text": t })),
        ItemKind::TrustRequest(p) => ("trust", json!({ "text": p })),
        ItemKind::PermissionDenied { tools, .. } => ("denied", json!({ "text": tools.join(", ") })),
        ItemKind::AutoBlocked(b) => ("blocked", json!({ "text": b.what, "name": b.tool_name, "reason": b.reason, "allowed": b.allowed })),
        ItemKind::PermissionRequest(r) => {
            let mut v = json!({ "request_id": r.id, "name": r.tool_name, "text": r.summary, "status": format!("{:?}", r.status).to_lowercase() });
            // What it would change, for a diff: an edit's two strings, or
            // what a write puts in the file.
            match &r.detail {
                Detail::Edit { path, old, new } => {
                    v["path"] = json!(path);
                    v["old"] = json!(old);
                    v["new"] = json!(new);
                    v["replace_all"] = json!(r.input["replace_all"].as_bool().unwrap_or(false));
                }
                Detail::Write { path, content } => {
                    v["path"] = json!(path);
                    v["content"] = json!(content);
                }
                Detail::Command(c) => v["command"] = json!(c),
                Detail::Questions(q) => v["questions"] = questions(q),
                Detail::Other(input) => v["input"] = json!(input),
            }
            // What the person answered to its questions.
            if let Some(answers) = &r.answers {
                v["answers"] = json!(answers);
            }
            ("permission", v)
        }
        ItemKind::Preview(p) => ("preview", json!({ "text": p })),
    };
    o.insert("kind".into(), kind.into());
    if let Value::Object(f) = fields {
        o.extend(f);
    }
    for (k, val) in [("file", &item.file), ("command", &item.command), ("parent", &item.parent), ("subagent", &item.subagent), ("description", &item.tool_description)] {
        if let Some(s) = val {
            o.insert(k.into(), s.clone().into());
        }
    }
    // What a message carried, by name, for its row.
    if !item.attachments.is_empty() {
        o.insert("attachments".into(), json!(item.attachments.iter().map(Attachment::label).collect::<Vec<_>>()));
    }
    // The pictures a tool handed back, as files, for a viewer that can draw them.
    if !item.pictures.is_empty() {
        o.insert("pictures".into(), json!(item.pictures));
    }
    v
}

pub fn state(s: &AgentState) -> (&'static str, Option<&str>) {
    match s {
        AgentState::Idle => ("idle", None),
        AgentState::Working => ("working", None),
        AgentState::Blocked(why) => ("blocked", Some(why)),
        AgentState::Done => ("done", None),
        AgentState::Error(why) => ("error", Some(why)),
    }
}

/// Waiting on the person: a prompt, a blocked action, an untrusted folder.
pub fn needs_you(s: &AgentSession) -> bool {
    matches!(s.state, AgentState::Blocked(_)) || s.pending_request().is_some()
}

/// The session's model, as its agent names it to people. Another agent's
/// is never the one Claude's settings choose.
pub fn model(s: &AgentSession) -> Option<&str> {
    match s.acp {
        None => s.display_model(),
        Some(_) => s.model.as_deref().or(s.model_choice.as_deref()).map(|m| s.model_name(m)),
    }
}

pub fn status(s: &AgentSession) -> Value {
    let (state, why) = state(&s.state);
    json!({
        "state": state,
        "why": why,
        "needs_you": needs_you(s),
        "activity": s.activity,
        "title": s.title,
        "agent": s.agent_name(),
        "model": model(s),
        // Another agent's own, to pick from; none for Claude, whose are known.
        "models": s.acp_models.iter().map(|(id, name)| json!({ "id": id, "name": name })).collect::<Vec<_>>(),
        "effort": s.effort().map(|e| e.as_str()),
        "mode": s.permission_mode.flag(),
        "cost": s.cost_usd,
        "context": s.context_used,
        "context_window": s.context_window,
        "history_loading": s.history_loading,
        "queued": s.queued.len(),
    })
}

/// What a viewer was last sent of one session.
#[derive(Default)]
pub struct Sent {
    items: Vec<(u64, u32)>,
    streaming: String,
    status: Value,
    version: Option<u64>,
}

/// The lines that bring a viewer from `sent` to the session as it is now;
/// none when nothing changed.
pub fn changes(key: &str, s: &AgentSession, sent: &mut Sent) -> Vec<Value> {
    let status = status(s);
    if sent.version == Some(s.version) && status == sent.status {
        return Vec::new();
    }
    sent.version = Some(s.version);
    let mut out = Vec::new();
    let t = now_ms();
    let same_prefix = sent.items.len() <= s.items.len() && sent.items.iter().zip(&s.items).all(|((id, _), i)| *id == i.id);
    if !same_prefix || sent.status.is_null() {
        out.push(json!({ "type": "reset", "session": key, "t": t, "items": s.items.iter().map(item).collect::<Vec<_>>() }));
        sent.streaming.clear();
    } else {
        let updated: Vec<Value> = sent.items.iter().zip(&s.items).filter(|((_, rev), i)| *rev != i.rev).map(|(_, i)| item(i)).collect();
        if !updated.is_empty() {
            out.push(json!({ "type": "update", "session": key, "t": t, "items": updated }));
        }
        if s.items.len() > sent.items.len() {
            out.push(json!({ "type": "append", "session": key, "t": t, "items": s.items[sent.items.len()..].iter().map(item).collect::<Vec<_>>() }));
        }
    }
    sent.items = s.items.iter().map(|i| (i.id, i.rev)).collect();
    if s.streaming != sent.streaming {
        if !sent.streaming.is_empty() && s.streaming.starts_with(&sent.streaming) {
            out.push(json!({ "type": "stream", "session": key, "t": t, "text": &s.streaming[sent.streaming.len()..] }));
        } else {
            out.push(json!({ "type": "stream_set", "session": key, "t": t, "text": s.streaming }));
        }
        sent.streaming = s.streaming.clone();
    }
    if status != sent.status {
        out.push(json!({ "type": "status", "session": key, "t": t, "status": status }));
        sent.status = status;
    }
    out
}
