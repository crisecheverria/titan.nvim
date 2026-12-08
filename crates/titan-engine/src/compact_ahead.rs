//! Compacting ahead (`compact-ahead`, Swift's `CompactAhead`): once a turn
//! ends with the context past a share of the window, a copy of the
//! conversation is compacted in the background while the session carries
//! on, and the session moves onto it at its next pause, so nobody has to
//! notice the context filling or wait for a compaction.
//!
//! Claude Code only compacts a conversation in place, so the copy is a
//! fork (`--fork-session`, cut at the reply the turn ended on) given
//! `/compact`. What the session said after that reply is appended to the
//! copy, as it is, when it moves over.
//!
//! Both steps block (a Claude run, a transcript read); the session hands
//! them out as jobs (`AgentSession::take_compact_job`) for the app to run
//! off the main thread.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::feed::{ItemKind, items_from_message};

/// A finished copy.
#[derive(Clone, Debug, PartialEq)]
pub struct Copy {
    pub conversation_id: String,
    /// The parent's reply the copy was cut at.
    pub cut_at: String,
    pub cost_usd: f64,
}

/// Fork the conversation at its reply and compact the fork.
pub struct MakeJob {
    pub run: u64,
    executable: PathBuf,
    arguments: Vec<String>,
    env: HashMap<String, String>,
    cwd: PathBuf,
    cut_at: String,
}

impl MakeJob {
    pub fn new(run: u64, executable: PathBuf, conversation: &str, cut_at: &str, model: Option<&str>, cwd: PathBuf, env: HashMap<String, String>) -> Self {
        let mut arguments: Vec<String> =
            ["-p", "--output-format", "json", "--resume", conversation, "--fork-session", "--resume-session-at", cut_at].iter().map(|s| s.to_string()).collect();
        if let Some(model) = model {
            arguments.extend(["--model".into(), model.into()]);
        }
        arguments.push("/compact".into());
        Self { run, executable, arguments, env, cwd, cut_at: cut_at.into() }
    }

    /// None when Claude failed or gave no conversation back.
    pub fn run(&self) -> Option<Copy> {
        let out = std::process::Command::new(&self.executable)
            .args(&self.arguments)
            .env_clear()
            .envs(&self.env)
            .current_dir(&self.cwd)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        parse(&out.stdout, &self.cut_at)
    }
}

/// `claude -p --output-format json`'s one result.
pub fn parse(data: &[u8], cut_at: &str) -> Option<Copy> {
    let result: Value = serde_json::from_slice(data).ok()?;
    if result["subtype"] != "success" || result["is_error"] == true {
        return None;
    }
    Some(Copy { conversation_id: result["session_id"].as_str()?.to_string(), cut_at: cut_at.into(), cost_usd: result["total_cost_usd"].as_f64().unwrap_or(0.) })
}

/// Move onto the copy: read what came after the cut, append it.
pub struct MoveJob {
    pub run: u64,
    pub copy: Copy,
    parent: PathBuf,
    target: PathBuf,
    /// The reply the session was at when the move was handed out; a turn
    /// since leaves the move for the next pause.
    pub mark: Option<String>,
}

/// How a move went.
pub enum Moved {
    /// Appended: the copy's compaction (sizes before and after) and how
    /// many messages came over as they were.
    Done { boundary: Value, kept: usize },
    /// Its cut is gone from the conversation: nothing to move onto.
    CutGone,
    Failed(String),
}

impl MoveJob {
    pub fn new(run: u64, copy: Copy, parent: PathBuf, target: PathBuf, mark: Option<String>) -> Self {
        Self { run, copy, parent, target, mark }
    }

    pub fn run(&self) -> Moved {
        let Some(tail) = tail(&self.parent, &self.copy.cut_at) else { return Moved::CutGone };
        if let Err(e) = append(&tail, &self.target, &self.copy.conversation_id) {
            return Moved::Failed(e);
        }
        Moved::Done { boundary: boundary(&self.target).unwrap_or(Value::Null), kept: tail.messages }
    }
}

/// What the copy has not got: the parent's entries after the cut.
#[derive(Debug, Default, PartialEq)]
pub struct Tail {
    /// Transcript entries, as written.
    pub lines: Vec<Value>,
    /// Of them, messages the person or Claude wrote.
    pub messages: usize,
}

/// The parent's entries after `cut_at`; None when the cut isn't in it (the
/// conversation was cleared or compacted since). Bookkeeping without a
/// place in the chain (modes, queue operations, costs) stays behind.
pub fn tail(parent: &Path, cut_at: &str) -> Option<Tail> {
    let data = std::fs::read(parent).ok()?;
    let mut tail = Tail::default();
    let mut found = false;
    for line in data.split(|&b| b == b'\n') {
        let Ok(row) = serde_json::from_slice::<Value>(line) else { continue };
        if found {
            if !row["uuid"].is_string() {
                continue;
            }
            if is_message(&row) {
                tail.messages += 1;
            }
            tail.lines.push(row);
        } else if row["uuid"].as_str() == Some(cut_at) {
            found = true;
        }
    }
    found.then_some(tail)
}

/// Append `tail` to the copy, chained onto its summary. The `/compact`
/// that made it, typed by Titan and not the person, is left out, so it
/// never shows in the history.
pub fn append(tail: &Tail, copy: &Path, conversation_id: &str) -> Result<(), String> {
    let data = std::fs::read(copy).map_err(|e| e.to_string())?;
    let rows: Vec<&[u8]> = data.split(|&b| b == b'\n').filter(|l| !l.is_empty()).collect();
    let parsed: Vec<Option<Value>> = rows.iter().map(|l| serde_json::from_slice(l).ok()).collect();
    let summary = parsed.iter().rposition(|r| r.as_ref().is_some_and(|r| r["isCompactSummary"] == true)).ok_or("the copy has no compaction summary")?;
    let leaf = parsed[summary].as_ref().and_then(|r| r["uuid"].as_str()).ok_or("the copy's summary has no id")?.to_string();
    let mut out = Vec::new();
    for (i, line) in rows.iter().enumerate() {
        // After the summary, only bookkeeping without a place in the chain stays.
        if i > summary && parsed[i].as_ref().is_some_and(|r| r["uuid"].is_string()) {
            continue;
        }
        out.extend_from_slice(line);
        out.push(b'\n');
    }
    let own: HashSet<&str> = tail.lines.iter().filter_map(|r| r["uuid"].as_str()).collect();
    let mut previous = Some(leaf);
    for row in &tail.lines {
        let mut row = row.clone();
        row["sessionId"] = Value::String(conversation_id.into());
        // Chained to what came before it in the copy, unless its parent came with it.
        if !row["parentUuid"].as_str().is_some_and(|p| own.contains(p)) {
            row["parentUuid"] = previous.clone().map(Value::String).unwrap_or(Value::Null);
        }
        if let Some(uuid) = row["uuid"].as_str() {
            previous = Some(uuid.to_string());
        }
        out.extend_from_slice(serde_json::to_string(&row).map_err(|e| e.to_string())?.as_bytes());
        out.push(b'\n');
    }
    // Nobody has the copy open yet: it is Titan's until the session moves over.
    let temp = copy.with_extension("jsonl.compact-ahead");
    std::fs::write(&temp, out).map_err(|e| e.to_string())?;
    std::fs::rename(&temp, copy).map_err(|e| e.to_string())
}

/// The copy's compaction, as the feed tells one: sizes before and after.
pub fn boundary(copy: &Path) -> Option<Value> {
    let data = std::fs::read(copy).ok()?;
    data.split(|&b| b == b'\n')
        .filter_map(|l| serde_json::from_slice::<Value>(l).ok())
        .rfind(|r| r["subtype"] == "compact_boundary")
        .map(|r| r.get("compactMetadata").cloned().unwrap_or(Value::Object(Default::default())))
}

/// A message the person or Claude wrote, not a tool's result.
fn is_message(row: &Value) -> bool {
    let Some(kind) = row["type"].as_str().filter(|t| *t == "user" || *t == "assistant") else { return false };
    if row["isMeta"] == true {
        return false;
    }
    items_from_message(&row["message"], kind, None).iter().any(|i| matches!(i.kind, ItemKind::User(_) | ItemKind::Assistant(_)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn write(path: &Path, rows: &[Value]) {
        std::fs::write(path, rows.iter().map(|r| r.to_string() + "\n").collect::<String>()).unwrap();
    }

    #[test]
    fn parsing_the_result() {
        let ok = br#"{"type":"result","subtype":"success","is_error":false,"session_id":"copy-1","total_cost_usd":0.02}"#;
        assert_eq!(parse(ok, "r1"), Some(Copy { conversation_id: "copy-1".into(), cut_at: "r1".into(), cost_usd: 0.02 }));
        assert_eq!(parse(br#"{"subtype":"error_during_execution","session_id":"x"}"#, "r1"), None);
        assert_eq!(parse(b"not json", "r1"), None);
    }

    #[test]
    fn moving_over() {
        let dir = std::env::temp_dir().join(format!("titan-compact-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (parent, copy) = (dir.join("parent.jsonl"), dir.join("copy.jsonl"));
        let user = |uuid: &str, parent: &str, text: &str| json!({"type":"user","uuid":uuid,"parentUuid":parent,"sessionId":"p","message":{"role":"user","content":text}});
        let reply = |uuid: &str, parent: &str, text: &str| json!({"type":"assistant","uuid":uuid,"parentUuid":parent,"sessionId":"p","message":{"role":"assistant","content":[{"type":"text","text":text}]}});
        write(&parent, &[
            user("u1", "", "first"),
            reply("r1", "u1", "one"),
            json!({"type":"queue-operation","operation":"enqueue"}),
            user("u2", "r1", "second"),
            reply("r2", "u2", "two"),
        ]);
        write(&copy, &[
            user("u1", "", "first"),
            json!({"type":"system","subtype":"compact_boundary","uuid":"b1","compactMetadata":{"preTokens":57000,"postTokens":20000}}),
            json!({"type":"user","uuid":"s1","isCompactSummary":true,"message":{"role":"user","content":"summary"}}),
            user("c1", "s1", "/compact"),
            json!({"type":"summary","summary":"t"}),
        ]);
        let t = tail(&parent, "r1").unwrap();
        assert_eq!((t.lines.len(), t.messages), (2, 2), "the bookkeeping row stays behind");
        assert!(tail(&parent, "gone").is_none());
        append(&t, &copy, "copy-1").unwrap();
        let rows: Vec<Value> = std::fs::read_to_string(&copy).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        let ids: Vec<&str> = rows.iter().filter_map(|r| r["uuid"].as_str()).collect();
        assert_eq!(ids, ["u1", "b1", "s1", "u2", "r2"], "Titan's /compact left out, the tail after the summary");
        let u2 = rows.iter().find(|r| r["uuid"] == "u2").unwrap();
        assert_eq!((u2["parentUuid"].as_str(), u2["sessionId"].as_str()), (Some("s1"), Some("copy-1")));
        assert_eq!(rows.iter().find(|r| r["uuid"] == "r2").unwrap()["parentUuid"], "u2", "a parent that came along is kept");
        assert!(rows.iter().any(|r| r["type"] == "summary"), "bookkeeping in the copy stays");
        assert_eq!(boundary(&copy).unwrap()["postTokens"], 20000);
        std::fs::remove_dir_all(&dir).ok();
    }
}
