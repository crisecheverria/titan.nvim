//! Claude's own transcripts, `<root>/projects/<slug>/<id>.jsonl`. Titan
//! writes none; it reads them to show a resumed conversation and its
//! context use, and Claude's `history.jsonl` for ↑ in the composer.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::feed::{self, FeedItem, ItemKind};
use crate::home::ClaudeHome;

/// Where a session's transcript lives. The folder name is the project path
/// with separators replaced, which is lossy, so a miss searches the root.
pub fn find(id: &str, project: &Path, home: &ClaudeHome) -> Option<PathBuf> {
    let file = format!("{id}.jsonl");
    for candidate in [project.to_path_buf(), std::fs::canonicalize(project).unwrap_or_default()] {
        let slug: String = candidate.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' }).collect();
        let direct = home.projects_dir().join(slug).join(&file);
        if direct.is_file() {
            return Some(direct);
        }
    }
    std::fs::read_dir(home.projects_dir()).ok()?.flatten().map(|e| e.path().join(&file)).find(|p| p.is_file())
}

/// The last `bytes` of a file from the start of a whole line, and whether
/// that is all of it. Transcripts run to tens of megabytes.
pub fn tail(path: &Path, bytes: u64) -> Option<(Vec<u8>, bool)> {
    let mut file = std::fs::File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    if size <= bytes {
        let mut data = Vec::new();
        file.read_to_end(&mut data).ok()?;
        return (!data.is_empty()).then_some((data, true));
    }
    file.seek(SeekFrom::Start(size - bytes)).ok()?;
    let mut data = Vec::new();
    file.read_to_end(&mut data).ok()?;
    let start = data.iter().position(|&b| b == b'\n').map_or(0, |i| i + 1);
    Some((data.split_off(start), false))
}

/// The folder Claude was last in, as its transcript records with each
/// entry: Bash's `cd` moves it, though the session's own folder stays.
pub fn last_cwd(path: &Path) -> Option<PathBuf> {
    let (data, _) = tail(path, 256 * 1024)?;
    String::from_utf8_lossy(&data)
        .lines()
        .rev()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find_map(|v| v["cwd"].as_str().filter(|c| !c.is_empty()).map(PathBuf::from))
}

/// Rebuild a past conversation: `--resume` gives Claude its history back,
/// but the process only emits the new turn, so without this the pane opens
/// blank. Only the last `limit` items: the tail is what anyone reads.
/// `through`: a message's uuid, the last entry wanted (a fork's history).
pub fn replay(path: &Path, limit: usize, through: Option<&str>) -> Vec<FeedItem> {
    replay_until(path, limit, through, None)
}

/// As `replay`, stopping at the first entry written at or after `before`
/// (Unix seconds): what a process the daemon kept was started with, its
/// own lines coming from the daemon's log.
pub fn replay_until(path: &Path, limit: usize, through: Option<&str>, before: Option<f64>) -> Vec<FeedItem> {
    let mut window: u64 = if through.is_none() && before.is_none() { 3_000_000 } else { u64::MAX };
    loop {
        let Some((data, whole)) = tail(path, window) else { return Vec::new() };
        let items = replay_lines(&data, limit, through, before);
        if whole || items.len() >= limit {
            return items;
        }
        window = window.saturating_mul(4);
    }
}

fn replay_lines(data: &[u8], limit: usize, through: Option<&str>, before: Option<f64>) -> Vec<FeedItem> {
    let mut items = Vec::new();
    for line in data.split(|&b| b == b'\n') {
        let Ok(event) = serde_json::from_slice::<Value>(line) else { continue };
        if let Some(before) = before
            && event["timestamp"].as_str().and_then(crate::agentd::parse_timestamp).is_some_and(|t| t >= before)
        {
            break;
        }
        if event["subtype"] == "compact_boundary" {
            items.push(FeedItem::notice(feed::compact_notice(&event["compactMetadata"])));
            continue;
        }
        let role = event["type"].as_str().unwrap_or("");
        if !(role == "user" || role == "assistant")
            || event["isSidechain"] == true
            || event["isMeta"] == true
            || event["isCompactSummary"] == true
            || !event["message"].is_object()
        {
            continue;
        }
        let uuid = event["uuid"].as_str();
        items.extend(feed::items_from_message(&event["message"], role, if role == "assistant" { uuid } else { None }));
        if through.is_some() && uuid == through {
            break;
        }
    }
    if items.len() > limit {
        items.drain(..items.len() - limit);
    }
    items
}

/// Context use as of the transcript's last reply.
pub fn last_context_tokens(path: &Path) -> Option<i64> {
    let (data, _) = tail(path, 1_000_000)?;
    data.split(|&b| b == b'\n').rev().find_map(|line| {
        let event: Value = serde_json::from_slice(line).ok()?;
        if event["type"] != "assistant" || event["isSidechain"] == true {
            return None;
        }
        feed::context_tokens(&event["message"]["usage"])
    })
}

/// The first thing actually asked, for a resumed session's title.
pub fn title_of(items: &[FeedItem]) -> Option<String> {
    items.iter().find_map(|i| match &i.kind {
        ItemKind::User(t) if crate::session::names_conversation(t) => Some(crate::session::condense(t)),
        _ => None,
    })
}

/// Prompts Claude Code saved for this folder in `history.jsonl`, newest first.
pub fn prompt_history(project: &Path, home: &ClaudeHome) -> Vec<String> {
    let Some((data, _)) = tail(&home.root.join("history.jsonl"), 2_000_000) else { return Vec::new() };
    let folder = project.to_string_lossy();
    data.split(|&b| b == b'\n')
        .rev()
        .filter_map(|line| {
            let entry: Value = serde_json::from_slice(line).ok()?;
            (entry["project"].as_str()?.trim_end_matches('/') == folder.trim_end_matches('/'))
                .then(|| entry["display"].as_str().map(String::from))?
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replays_a_transcript() {
        let dir = std::env::temp_dir().join(format!("titan-transcript-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.jsonl");
        let lines = [
            r#"{"type":"user","message":{"role":"user","content":"hello there"},"uuid":"u1"}"#,
            r#"{"type":"user","isMeta":true,"message":{"role":"user","content":"caveat"}}"#,
            r#"{"type":"assistant","uuid":"a1","message":{"role":"assistant","content":[{"type":"text","text":"Hi"},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls","description":"List files"}}],"usage":{"input_tokens":10,"output_tokens":5}}}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"a\nb"}]}}"#,
            r#"{"type":"system","subtype":"compact_boundary","compactMetadata":{"preTokens":31000,"postTokens":2300,"trigger":"auto"}}"#,
        ];
        std::fs::write(&path, lines.join("\n")).unwrap();
        let items = replay(&path, 400, None);
        let kinds: Vec<String> = items.iter().map(|i| format!("{:?}", i.kind).split(['(', ' ']).next().unwrap().to_string()).collect();
        assert_eq!(kinds, ["User", "Assistant", "Tool", "ToolResult", "Notice"]);
        assert_eq!(items[1].message_id.as_deref(), Some("a1"));
        assert_eq!(items[2].tool_line(), Some("List files"));
        assert!(matches!(&items[4].kind, ItemKind::Notice(t) if t == "Conversation compacted: 31k → 2.3k tokens, automatically as the context filled"));
        assert_eq!(last_context_tokens(&path), Some(15));
        assert_eq!(replay(&path, 400, Some("a1")).len(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_folder_claude_was_last_in() {
        let dir = std::env::temp_dir().join(format!("titan-cwd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.jsonl");
        std::fs::write(&path, "{\"type\":\"user\",\"cwd\":\"/p\"}\n{\"type\":\"assistant\",\"cwd\":\"/p/app\"}\n{\"type\":\"summary\"}\n").unwrap();
        assert_eq!(last_cwd(&path), Some(PathBuf::from("/p/app")));
        std::fs::write(&path, "{\"type\":\"summary\"}\n").unwrap();
        assert_eq!(last_cwd(&path), None);
    }
}
