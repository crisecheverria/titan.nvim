//! A conversation's workflow runs, as Claude Code keeps them beside its
//! transcript: what `/workflows` shows in Claude Code's own terminal, which
//! a session Titan runs (stream-json) can't open.
//!
//! In the conversation's folder (`<projects>/<slug>/<id>/`):
//! - `subagents/workflows/<run>/journal.jsonl`: written as the run goes, a
//!   line per step: `launched`, `started` (an agent: agentId, label,
//!   phase), `result` (its answer), and others not known here.
//! - `subagents/workflows/<run>/agent-<id>.jsonl` and `.meta.json`: each
//!   agent's conversation, and its model and phase.
//! - `workflows/<run>.json`: written when the run ends: its status, time,
//!   tokens, phases, and each agent's last state.
//! - `workflows/scripts/<name>-<run>.js`: its script, whose `meta` names
//!   the phases while it runs.
//!
//! None of this is a published format: a field missing is left out, not an
//! error.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::seen_files::SeenFiles;

/// How much of an agent's transcript is read, from its end, for what it
/// is doing now.
const TAIL_BYTES: u64 = 256 * 1024;
const LINE_LIMIT: usize = 120;

/// The folder beside a conversation's transcript `<id>.jsonl`.
pub fn conversation_folder(transcript: &Path) -> PathBuf {
    transcript.with_extension("")
}

/// The folder of conversation `id`, of project `cwd`, under `home`.
pub fn folder_of(id: &str, cwd: &Path, home: &crate::home::ClaudeHome) -> Option<PathBuf> {
    crate::transcript::find(id, cwd, home).map(|t| conversation_folder(&t))
}

/// Whether `id` can name a run or an agent: never a path.
pub fn is_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// A run's id from a file or folder name in it (`wf_…`, `wf_….json`).
fn run_id(name: &str) -> Option<String> {
    let id = name.trim_end_matches(".json");
    (id.starts_with("wf_") && is_id(id)).then(|| id.to_string())
}

/// The runs in conversation folder `folder`, newest first.
pub fn runs(folder: &Path) -> Vec<Value> {
    runs_seen(folder, &mut SeenFiles::default())
}

/// `runs`, for one who asks again and again: only what changed is read.
pub fn runs_seen(folder: &Path, files: &mut SeenFiles) -> Vec<Value> {
    let mut ids: Vec<String> = Vec::new();
    for dir in [folder.join("subagents").join("workflows"), folder.join("workflows")] {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for id in entries.flatten().filter_map(|e| run_id(&e.file_name().to_string_lossy())) {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    let mut runs: Vec<Value> = ids.iter().map(|id| run_seen(folder, id, files)).collect();
    runs.sort_by_key(|r| std::cmp::Reverse(r["started"].as_u64().unwrap_or(0)));
    runs
}

/// Run `id` of conversation folder `folder`.
pub fn run(folder: &Path, id: &str) -> Value {
    run_seen(folder, id, &mut SeenFiles::default())
}

fn run_seen(folder: &Path, id: &str, files: &mut SeenFiles) -> Value {
    let steps = folder.join("subagents").join("workflows").join(id);
    let ended = read_json(files, &folder.join("workflows").join(format!("{id}.json")));
    let script = script_of(folder, id, files);
    let name = ended
        .as_ref()
        .and_then(|e| e["workflowName"].as_str().map(String::from))
        .or_else(|| script.as_ref().map(|(name, _)| name.clone()))
        .unwrap_or_else(|| "workflow".into());
    let phases: Vec<String> = match ended.as_ref().and_then(|e| e["phases"].as_array()) {
        Some(p) => p.iter().filter_map(|p| p["title"].as_str().map(String::from)).collect(),
        None => script.as_ref().map(|(_, phases)| phases.to_vec()).unwrap_or_default(),
    };
    let agents = agents(&steps, ended.as_deref(), files);
    let started = ended.as_ref().and_then(|e| e["startTime"].as_u64()).or_else(|| first_written(&steps));
    let status = ended
        .as_ref()
        .and_then(|e| e["status"].as_str().map(String::from))
        .unwrap_or_else(|| "running".into());
    let phase = agents.iter().rev().find_map(|a| a["phase"].as_str().map(String::from));
    let mut v = json!({
        "id": id, "name": name, "status": status, "phases": phases, "agents": agents,
    });
    let mut set = |k: &str, value: Option<Value>| {
        if let Some(value) = value.filter(|v| !v.is_null()) {
            v[k] = value;
        }
    };
    set("started", started.map(Value::from));
    set("phase", phase.map(Value::from));
    if let Some(e) = &ended {
        set("duration_ms", e.get("durationMs").cloned());
        set("tokens", e.get("totalTokens").cloned());
        set("tool_calls", e.get("totalToolCalls").cloned());
        set("error", e["error"].as_str().map(|s| Value::from(first_line(s))));
        set("summary", e["summary"].as_str().map(|s| Value::from(first_line(s))));
        set("result", e.get("result").filter(|r| !r.is_null()).map(|r| Value::from(said(r))));
    }
    v
}

/// The agents of a run, in the order they started: from its journal, with
/// what the end's file says of each, and for one still going, what its
/// transcript says it does now.
fn agents(steps: &Path, ended: Option<&Value>, files: &mut SeenFiles) -> Vec<Value> {
    let mut out = journal_agents(steps, files);
    // Agents the journal hasn't named yet, from their own files.
    for id in agent_files(steps) {
        agent_at(&mut out, &id);
    }
    let progress: Vec<&Value> = ended
        .and_then(|e| e["workflowProgress"].as_array())
        .map(|p| p.iter().filter(|p| p["type"] == "workflow_agent").collect())
        .unwrap_or_default();
    for a in out.iter_mut() {
        let id = a["id"].as_str().unwrap_or_default().to_string();
        if let Some(meta) = read_json(files, &steps.join(format!("agent-{id}.meta.json"))) {
            from_meta(a, &meta);
        }
        if let Some(p) = progress.iter().find(|p| p["agentId"] == id.as_str()) {
            from_progress(a, p);
        }
        from_transcript(a, &steps.join(format!("agent-{id}.jsonl")), &id, files);
    }
    out
}

/// Where agent `id` is in `out`, added (running) when it isn't.
fn agent_at(out: &mut Vec<Value>, id: &str) -> usize {
    if let Some(i) = out.iter().position(|a| a["id"] == id) {
        return i;
    }
    out.push(json!({ "id": id, "state": "running" }));
    out.len() - 1
}

/// The agents the journal names, and how each stands by it.
fn journal_agents(steps: &Path, files: &mut SeenFiles) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let journal = files.read(&steps.join("journal.jsonl"), read_lines).unwrap_or_default();
    for line in journal.iter() {
        let Some(id) = line["agentId"].as_str().filter(|id| is_id(id)) else { continue };
        let i = agent_at(&mut out, id);
        let a = &mut out[i];
        match line["type"].as_str().unwrap_or_default() {
            "started" => {
                a["label"] = line["label"].clone();
                a["phase"] = line["phase"].clone();
                a["state"] = "running".into();
            }
            "result" => {
                a["state"] = "done".into();
                a["summary"] = Value::from(said(&line["result"]));
            }
            other => a["state"] = Value::from(other),
        }
    }
    out
}

/// The agents with a transcript in `steps`, oldest first.
fn agent_files(steps: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(steps) else { return Vec::new() };
    let mut found: Vec<(u64, String)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let id = name.strip_prefix("agent-")?.strip_suffix(".jsonl")?.to_string();
            is_id(&id).then(|| (created_ms(&e.path()).unwrap_or(0), id))
        })
        .collect();
    found.sort();
    found.into_iter().map(|(_, id)| id).collect()
}

/// What an agent's `.meta.json` adds: its model, and its label and phase
/// when the journal hasn't said them.
fn from_meta(a: &mut Value, meta: &Value) {
    if a["label"].is_null() {
        a["label"] = meta["description"].clone();
    }
    if a["phase"].is_null() {
        a["phase"] = meta["workflowPhase"].clone();
    }
    a["model"] = meta["model"].clone();
}

/// What the end's file says of an agent: its model, how one the journal
/// left going ended, and its last tool.
fn from_progress(a: &mut Value, p: &Value) {
    if let Some(model) = p["model"].as_str() {
        a["model"] = model.into();
    }
    let state = p["state"].as_str().map(|s| if s == "progress" { "stopped" } else { s });
    if let Some(state) = state.filter(|_| a["state"] == "running") {
        a["state"] = state.into();
    }
    if let Some(tool) = p["lastToolName"].as_str() {
        a["last"] = Value::from(clip(&format!("{tool}: {}", p["lastToolSummary"].as_str().unwrap_or_default())));
    }
}

/// What its transcript adds: what it last did, unless known, and where it is.
fn from_transcript(a: &mut Value, transcript: &Path, id: &str, files: &mut SeenFiles) {
    if let Some(last) = a["last"].is_null().then(|| last_step_seen(transcript, files)).flatten() {
        a["last"] = last.into();
    }
    if a["label"].is_null() {
        a["label"] = Value::from(id);
    }
    if transcript.is_file() {
        a["transcript"] = Value::from(transcript.to_string_lossy().into_owned());
    }
}

/// Agent `agent`'s transcript in run `run` of folder `folder`, when there.
pub fn agent_transcript(folder: &Path, run: &str, agent: &str) -> Option<PathBuf> {
    if !is_id(run) || !is_id(agent) {
        return None;
    }
    let path = folder.join("subagents").join("workflows").join(run).join(format!("agent-{agent}.jsonl"));
    path.is_file().then_some(path)
}

/// Agent `agent`'s conversation in run `run` as plain text, for reading.
pub fn agent_text(folder: Option<&Path>, run: &str, agent: &str) -> String {
    folder
        .and_then(|f| agent_transcript(f, run, agent))
        .map(|p| crate::workers::transcript_all(&crate::transcript::replay_agent(&p, 400), 4_000))
        .unwrap_or_else(|| "No transcript for that agent.".into())
}

fn last_step_seen(transcript: &Path, files: &mut SeenFiles) -> Option<String> {
    files.read(transcript, last_step)?.as_ref().clone()
}

/// A subagent the conversation started itself, as Claude Code's files have
/// it. What they don't say is left out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OwnAgent {
    /// Its id, which is its task's too while it runs in the background.
    pub id: String,
    /// The Agent call that started it.
    pub call: Option<String>,
    pub kind: Option<String>,
    pub title: Option<String>,
    pub model: Option<String>,
    pub finished: bool,
    /// What it last did.
    pub last: Option<String>,
    /// When its transcript was begun and last written, in milliseconds.
    pub started: Option<u64>,
    pub written: Option<u64>,
}

/// The subagents the conversation of `folder` started itself, oldest first:
/// not a workflow's, nor one another subagent started.
pub fn own_agents(folder: &Path, files: &mut SeenFiles) -> Vec<OwnAgent> {
    let dir = folder.join("subagents");
    agent_files(&dir).into_iter().filter_map(|id| own_agent(&dir, id, files)).collect()
}

/// None when its `.meta.json` isn't there, or is half written.
fn own_agent(dir: &Path, id: String, files: &mut SeenFiles) -> Option<OwnAgent> {
    let meta = read_json(files, &dir.join(format!("agent-{id}.meta.json")))?;
    let nested = meta["spawnDepth"].as_u64().is_some_and(|depth| depth > 1) || meta["inWorkflowRun"] == true;
    if nested || !meta.is_object() {
        return None;
    }
    let transcript = dir.join(format!("agent-{id}.jsonl"));
    let said = |key: &str| meta[key].as_str().filter(|s| !s.is_empty()).map(String::from);
    Some(OwnAgent {
        call: said("toolUseId"),
        kind: said("agentType"),
        title: said("description"),
        model: said("model"),
        finished: meta["finished"] == true,
        last: last_step_seen(&transcript, files),
        started: created_ms(&transcript),
        written: std::fs::metadata(&transcript).ok().and_then(|m| m.modified().ok()).and_then(millis),
        id,
    })
}

/// What an agent last did, from the end of its transcript: its last tool
/// and what it was given, else the start of its last reply.
fn last_step(transcript: &Path) -> Option<String> {
    let lines = tail_lines(transcript);
    for line in lines.iter().rev() {
        if line["type"] != "assistant" {
            continue;
        }
        let content = line["message"]["content"].as_array()?;
        if let Some(tool) = content.iter().rev().find(|c| c["type"] == "tool_use") {
            let name = tool["name"].as_str().unwrap_or("tool");
            return Some(clip(&format!("{name}: {}", input_summary(&tool["input"]))));
        }
        if let Some(text) = content.iter().rev().find_map(|c| c["text"].as_str().filter(|t| !t.trim().is_empty())) {
            return Some(clip(text));
        }
    }
    None
}

/// The part of a tool's input that says what it does.
fn input_summary(input: &Value) -> String {
    for key in ["command", "file_path", "path", "pattern", "query", "url", "description", "prompt"] {
        if let Some(s) = input[key].as_str() {
            return first_line(s);
        }
    }
    input.as_object().and_then(|o| o.values().find_map(|v| v.as_str().map(first_line))).unwrap_or_default()
}

/// A result as one line: its `summary`, else its text.
fn said(result: &Value) -> String {
    let text = match result {
        Value::String(s) => s.clone(),
        Value::Object(o) => o
            .get("summary")
            .or_else(|| o.get("text"))
            .and_then(Value::as_str)
            .map(String::from)
            .unwrap_or_else(|| result.to_string()),
        Value::Null => String::new(),
        other => other.to_string(),
    };
    clip(&first_line(&text))
}

/// The script of run `id` (`<name>-<id>.js`): its name and its phases.
fn script_of(folder: &Path, id: &str, files: &mut SeenFiles) -> Option<(String, Arc<Vec<String>>)> {
    let suffix = format!("-{id}.js");
    let entry = std::fs::read_dir(folder.join("workflows").join("scripts"))
        .ok()?
        .flatten()
        .find(|e| e.file_name().to_string_lossy().ends_with(&suffix))?;
    let file = entry.file_name().to_string_lossy().into_owned();
    let name = file.strip_suffix(&suffix).unwrap_or("workflow").to_string();
    let phases = files.read(&entry.path(), |p| phase_titles(&std::fs::read_to_string(p).unwrap_or_default()))?;
    Some((name, phases))
}

/// The phases' titles in a script's `meta`: each `title: '...'` (or "..."
/// or `...`) between `phases:` and the `]` closing them.
fn phase_titles(script: &str) -> Vec<String> {
    let Some(body) = phases_block(script) else { return Vec::new() };
    body.split("title").skip(1).filter_map(quoted).collect()
}

/// The `[...]` after `phases` in a script, nested brackets kept whole.
fn phases_block(script: &str) -> Option<&str> {
    let rest = &script[script.find("phases")?..];
    let open = rest.find('[')?;
    let mut depth = 0;
    for (i, c) in rest[open..].char_indices() {
        depth += match c {
            '[' => 1,
            ']' => -1,
            _ => 0,
        };
        if depth == 0 {
            return Some(&rest[open..open + i]);
        }
    }
    Some(&rest[open..])
}

/// The quoted text after `: ` at the start of `after`: `: 'Plan', ...` is Plan.
fn quoted(after: &str) -> Option<String> {
    let tail = after.trim_start_matches([' ', '\t', '\n', '\r', ':']);
    let quote = tail.chars().next().filter(|c| matches!(c, '\'' | '"' | '`'))?;
    let close = tail[1..].find(quote)?;
    Some(tail[1..1 + close].to_string())
}

fn first_line(s: &str) -> String {
    s.trim().lines().next().unwrap_or_default().trim().to_string()
}

fn clip(s: &str) -> String {
    let s = first_line(s);
    if s.chars().count() <= LINE_LIMIT {
        return s;
    }
    format!("{}…", s.chars().take(LINE_LIMIT - 1).collect::<String>())
}

/// None when it isn't there or isn't whole.
fn read_json(files: &mut SeenFiles, path: &Path) -> Option<Arc<Value>> {
    let read = |p: &Path| std::fs::read_to_string(p).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    files.read(path, read).filter(|v| !v.is_null())
}

fn read_lines(path: &Path) -> Vec<Value> {
    // One line cut in the middle of a letter doesn't lose the others.
    std::fs::read(path)
        .map(|t| String::from_utf8_lossy(&t).lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
        .unwrap_or_default()
}

/// The whole lines in the last TAIL_BYTES of a file.
fn tail_lines(path: &Path) -> Vec<Value> {
    let Ok(mut file) = std::fs::File::open(path) else { return Vec::new() };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let from = len.saturating_sub(TAIL_BYTES);
    if file.seek(SeekFrom::Start(from)).is_err() {
        return Vec::new();
    }
    let mut bytes = Vec::new();
    if file.read_to_end(&mut bytes).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut lines = text.lines();
    if from > 0 {
        lines.next(); // cut in the middle
    }
    lines.filter_map(|l| serde_json::from_str(l).ok()).collect()
}

fn created_ms(path: &Path) -> Option<u64> {
    let meta = std::fs::metadata(path).ok()?;
    let t = meta.created().or_else(|_| meta.modified()).ok()?;
    millis(t)
}

fn millis(t: SystemTime) -> Option<u64> {
    Some(t.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64)
}

/// When a run began, by its oldest file, when its end's file doesn't say.
fn first_written(steps: &Path) -> Option<u64> {
    std::fs::read_dir(steps).ok()?.flatten().filter_map(|e| created_ms(&e.path())).min()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// A folder of the test's own: tests run at once.
    fn folder(test: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("titan-workflows-{}-{test}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    const SCRIPT: &str = "export const meta = {\n  name: 'code-change',\n  phases: [\n    { title: 'Plan', detail: 'a [b]' },\n    { title: \"Implement\" },\n  ],\n}\nphase('Plan')\n";

    #[test]
    fn a_run_going_on_from_its_journal_and_script() {
        let f = folder("going");
        let steps = f.join("subagents/workflows/wf_abc-123");
        write(&f.join("workflows/scripts/code-change-wf_abc-123.js"), SCRIPT);
        write(
            &steps.join("journal.jsonl"),
            concat!(
                "{\"type\":\"launched\",\"inputSha256\":\"x\"}\n",
                "{\"type\":\"started\",\"agentId\":\"a1\",\"label\":\"plan (fable)\",\"phase\":\"Plan\"}\n",
                "{\"type\":\"result\",\"agentId\":\"a1\",\"result\":{\"summary\":\"Plan only.\\nMore.\"}}\n",
                "{\"type\":\"started\",\"agentId\":\"a2\",\"label\":\"implement (opus)\",\"phase\":\"Implement\"}\n",
            ),
        );
        write(&steps.join("agent-a1.jsonl"), "");
        write(&steps.join("agent-a2.meta.json"), "{\"model\":\"opus\",\"workflowPhase\":\"Implement\"}");
        write(
            &steps.join("agent-a2.jsonl"),
            "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"name\":\"Bash\",\"input\":{\"command\":\"cargo test\\nmore\"}}]}}\n{\"type\":\"user\"}\n",
        );
        let all = runs(&f);
        assert_eq!(all.len(), 1, "{all:?}");
        let r = &all[0];
        assert_eq!(r["name"], "code-change");
        assert_eq!(r["status"], "running");
        assert_eq!(r["phases"], json!(["Plan", "Implement"]));
        assert_eq!(r["phase"], "Implement");
        let agents = r["agents"].as_array().unwrap();
        assert_eq!(agents[0]["state"], "done");
        assert_eq!(agents[0]["summary"], "Plan only.");
        assert_eq!(agents[1]["state"], "running");
        assert_eq!(agents[1]["model"], "opus");
        assert_eq!(agents[1]["last"], "Bash: cargo test");
        assert!(agent_transcript(&f, "wf_abc-123", "a2").is_some());
        assert!(agent_transcript(&f, "wf_abc-123", "../a2").is_none());
        let _ = std::fs::remove_dir_all(&f);
    }

    #[test]
    fn a_run_ended_from_its_file() {
        let f = folder("ended");
        write(&f.join("subagents/workflows/wf_end/journal.jsonl"), "{\"type\":\"started\",\"agentId\":\"a1\",\"label\":\"plan\",\"phase\":\"Plan\"}\n");
        write(
            &f.join("workflows/wf_end.json"),
            &json!({
                "workflowName": "code-change", "status": "killed", "startTime": 5, "durationMs": 54877,
                "totalTokens": 80960, "totalToolCalls": 11, "error": "Error: Workflow aborted\n    at run",
                "phases": [{ "title": "Plan" }, { "title": "QA" }],
                "workflowProgress": [
                    { "type": "workflow_phase", "index": 1, "title": "Plan" },
                    { "type": "workflow_agent", "agentId": "a1", "model": "claude-fable-5-2", "state": "progress", "lastToolName": "Bash", "lastToolSummary": "grep x" },
                ],
            })
            .to_string(),
        );
        let r = run(&f, "wf_end");
        assert_eq!(r["status"], "killed");
        assert_eq!(r["started"], 5);
        assert_eq!(r["error"], "Error: Workflow aborted");
        assert_eq!(r["phases"], json!(["Plan", "QA"]));
        let a = &r["agents"][0];
        assert_eq!(a["state"], "stopped");
        assert_eq!(a["model"], "claude-fable-5-2");
        assert_eq!(a["last"], "Bash: grep x");
        let _ = std::fs::remove_dir_all(&f);
    }

    #[test]
    fn the_agents_a_conversation_started_itself() {
        let f = folder("own");
        let dir = f.join("subagents");
        let step = "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"name\":\"Edit\",\"input\":{\"file_path\":\"/p/a.rs\"}}]}}\n";
        let agent = |id: &str, meta: &str| {
            write(&dir.join(format!("agent-{id}.jsonl")), step);
            write(&dir.join(format!("agent-{id}.meta.json")), meta);
        };
        agent("a1", r#"{"agentType":"Plan","description":"Plan it","toolUseId":"tu1","spawnDepth":1,"model":"opus"}"#);
        agent("a2", r#"{"description":"Done","toolUseId":"tu2","spawnDepth":1,"finished":true}"#);
        agent("a3", r#"{"description":"Another agent's","spawnDepth":2}"#);
        agent("a4", r#"{"description":"Half wri"#);
        agent("a5", "{}");
        agent("a6", "[1]");
        let mut files = SeenFiles::default();
        let mut found = own_agents(&f, &mut files);
        found.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(found.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["a1", "a2", "a5"]);
        let a = &found[0];
        assert_eq!((a.call.as_deref(), a.kind.as_deref(), a.title.as_deref(), a.model.as_deref()), (Some("tu1"), Some("Plan"), Some("Plan it"), Some("opus")));
        assert_eq!((a.finished, a.last.as_deref()), (false, Some("Edit: /p/a.rs")));
        assert!(a.started.is_some() && a.written.is_some());
        assert!(found[1].finished);
        // Asked again, nothing is read; one that went on, only its own.
        let reads = files.reads;
        assert_eq!(own_agents(&f, &mut files).len(), 3);
        assert_eq!(files.reads, reads);
        write(&dir.join("agent-a1.jsonl"), &format!("{step}{}", step.replace("a.rs", "b.rs")));
        assert!(own_agents(&f, &mut files).iter().any(|a| a.last.as_deref() == Some("Edit: /p/b.rs")));
        assert_eq!(files.reads, reads + 1);
        let _ = std::fs::remove_dir_all(&f);
    }

    #[test]
    fn an_ended_run_is_read_once() {
        let f = folder("once");
        write(&f.join("subagents/workflows/wf_1/journal.jsonl"), "{\"type\":\"started\",\"agentId\":\"a1\"}\n");
        write(&f.join("workflows/wf_1.json"), "{\"workflowName\":\"x\",\"status\":\"completed\"}");
        let mut files = SeenFiles::default();
        let first = runs_seen(&f, &mut files);
        let reads = files.reads;
        assert_eq!((runs_seen(&f, &mut files), files.reads), (first.clone(), reads));
        assert_eq!(first, runs(&f));
        let _ = std::fs::remove_dir_all(&f);
    }

    #[test]
    fn no_runs_is_empty() {
        assert!(runs(&folder("none")).is_empty());
    }
}
