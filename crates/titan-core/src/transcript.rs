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

/// What `carry` found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Carried {
    /// No home has the conversation.
    Nowhere,
    /// `home` has all of it.
    Whole,
    /// `home` has it, and the transcript at this path is another version of
    /// it: each went on without the other. Left as it is.
    Split(PathBuf),
}

impl Carried {
    pub fn found(&self) -> bool {
        *self != Self::Nowhere
    }

    /// What to say in the feed of the session carrying it on under `home`,
    /// when there are two versions.
    pub fn notice(&self, home: &ClaudeHome) -> Option<String> {
        let Self::Split(other) = self else { return None };
        Some(format!(
            "This Space's conversation has two versions, one for each Claude account it ran as, and they differ. \
This one goes on from {}, its project's account. The other is kept as it was: {}",
            home.root.display(),
            other.display()
        ))
    }
}

/// Has `home` hold conversation `id` of the folder `project`, when an
/// account takes it over: its transcript, and the folder beside it
/// (subagents, long tool results), copied from whichever of `homes` has it
/// last written. Nothing is ever moved or cut short: one `home` has already
/// is kept, or replaced by a longer one that starts with all it says. Only
/// a whole transcript is ever seen there.
pub fn carry(id: &str, project: &Path, homes: &[ClaudeHome], home: &ClaudeHome) -> std::io::Result<Carried> {
    let has = find(id, project, home);
    let others = newest_first(homes.iter().filter(|h| h.root != home.root).filter_map(|h| find(id, project, h)));
    let mut from = None;
    for other in &others {
        if match &has {
            None => true,
            Some(has) => goes_on(other, has)?,
        } {
            from = Some(other);
            break;
        }
    }
    // One that can't be read isn't known to differ.
    let told = |kept: &Path| match others.iter().find(|o| differs(o, kept).unwrap_or(false)) {
        Some(other) => Carried::Split(other.clone()),
        None => Carried::Whole,
    };
    let Some(from) = from else { return Ok(has.map_or(Carried::Nowhere, |has| told(&has))) };
    let to = match has {
        Some(has) => has,
        None => home.projects_dir().join(from.parent().and_then(Path::file_name).unwrap_or_default()).join(format!("{id}.jsonl")),
    };
    if let Some(folder) = to.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let beside = from.with_extension("");
    if beside.is_dir() {
        copy_folder(&beside, &to.with_extension(""))?;
    }
    // The transcript last, and whole at once: found means all of it is there.
    let part = to.with_extension(format!("jsonl.titan-{}", std::process::id()));
    std::fs::copy(from, &part).and_then(|_| std::fs::rename(&part, &to)).inspect_err(|_| {
        let _ = std::fs::remove_file(&part);
    })?;
    Ok(told(&to))
}

/// Which of `homes` has conversation `id`: the one that wrote it last.
pub fn holder<'a>(id: &str, project: &Path, homes: &'a [ClaudeHome]) -> Option<&'a ClaudeHome> {
    let newest = newest_first(homes.iter().filter_map(|h| find(id, project, h))).into_iter().next()?;
    homes.iter().find(|h| newest.starts_with(&h.root))
}

fn newest_first(paths: impl Iterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = paths.collect();
    paths.sort_by_key(|p| std::cmp::Reverse(std::fs::metadata(p).and_then(|m| m.modified()).ok()));
    paths
}

/// Whether transcript `longer` is `shorter` and more.
fn goes_on(longer: &Path, shorter: &Path) -> std::io::Result<bool> {
    if std::fs::metadata(longer)?.len() <= std::fs::metadata(shorter)?.len() {
        return Ok(false);
    }
    Ok(std::fs::read(longer)?.starts_with(&std::fs::read(shorter)?))
}

/// Whether neither transcript is the start of the other.
fn differs(a: &Path, b: &Path) -> std::io::Result<bool> {
    let (a, b) = (std::fs::read(a)?, std::fs::read(b)?);
    Ok(!a.starts_with(&b) && !b.starts_with(&a))
}

fn copy_folder(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let (kind, source, target) = (entry.file_type()?, entry.path(), to.join(entry.file_name()));
        if kind.is_dir() {
            copy_folder(&source, &target)?;
        } else if kind.is_symlink() {
            if target.symlink_metadata().is_err() {
                std::os::unix::fs::symlink(std::fs::read_link(&source)?, &target)?;
            }
        } else if kind.is_file() {
            std::fs::copy(&source, &target)?;
        }
    }
    Ok(())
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
        let items = replay_lines(&data, limit, Window { through, before, sidechain: false });
        if whole || items.len() >= limit {
            return items;
        }
        window = window.saturating_mul(4);
    }
}

/// A subagent's own transcript (a workflow's agent), whose every line is a
/// side chain of the conversation that started it: the last `limit` items.
pub fn replay_agent(path: &Path, limit: usize) -> Vec<FeedItem> {
    let Some((data, _)) = tail(path, 3_000_000) else { return Vec::new() };
    replay_lines(&data, limit, Window { through: None, before: None, sidechain: true })
}

/// Which lines of a transcript are replayed.
struct Window<'a> {
    /// Up to this message, and it.
    through: Option<&'a str>,
    /// Only what was written before then (Unix seconds).
    before: Option<f64>,
    /// The lines of a side chain are the conversation (a subagent's own
    /// transcript), not left out.
    sidechain: bool,
}

/// Whether `event` is a message of the conversation shown, of `role`.
fn is_message(event: &Value, role: &str, sidechain: bool) -> bool {
    let hidden = ["isMeta", "isCompactSummary"].iter().any(|k| event[*k] == true);
    (role == "user" || role == "assistant")
        && (sidechain || event["isSidechain"] != true)
        && !hidden
        && event["message"].is_object()
}

/// Claude Code's notice that a background task ended, in either form a
/// transcript has it: a message, or, taken into a running turn, an
/// attachment.
fn task_notice(event: &Value) -> Option<String> {
    let attachment = &event["attachment"];
    let text = match event["type"].as_str()? {
        "user" => feed::flatten(&event["message"]["content"]),
        "attachment" if attachment["type"] == "queued_command" && attachment["commandMode"] == "task-notification" => feed::flatten(&attachment["prompt"]),
        _ => return None,
    };
    feed::is_task_notice(&text).then_some(text)
}

/// Shows what is in a transcript beside its messages: a compaction, a
/// background task's end. False when `event` is neither.
fn replay_aside(event: &Value, items: &mut Vec<FeedItem>) -> bool {
    if event["subtype"] == "compact_boundary" {
        items.push(FeedItem::notice(feed::compact_notice(&event["compactMetadata"])));
        return true;
    }
    let notice = task_notice(event);
    if let Some(notice) = &notice {
        feed::end_task(items, notice);
    }
    notice.is_some()
}

fn replay_lines(data: &[u8], limit: usize, window: Window) -> Vec<FeedItem> {
    let Window { through, before, sidechain } = window;
    let mut items = Vec::new();
    for line in data.split(|&b| b == b'\n') {
        let Ok(event) = serde_json::from_slice::<Value>(line) else { continue };
        if let Some(before) = before
            && event["timestamp"].as_str().and_then(crate::agentd::parse_timestamp).is_some_and(|t| t >= before)
        {
            break;
        }
        if replay_aside(&event, &mut items) {
            continue;
        }
        let role = event["type"].as_str().unwrap_or("");
        if !is_message(&event, role, sidechain) {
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
    fn a_background_agents_end_is_replayed() {
        let notice = |status: &str| format!("<task-notification>\n<tool-use-id>a1</tool-use-id>\n<status>{status}</status>\n<summary>It {status}</summary>\n</task-notification>");
        let launch = [
            serde_json::json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "a1", "name": "Agent", "input": {"prompt": "look"}}]}}),
            serde_json::json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "a1", "content": [{"type": "text", "text": "Async agent launched successfully."}]}]}}),
        ];
        let ends = [
            serde_json::json!({"type": "user", "message": {"role": "user", "content": notice("completed")}}),
            serde_json::json!({"type": "attachment", "attachment": {"type": "queued_command", "commandMode": "task-notification", "prompt": notice("completed")}}),
        ];
        let replayed = |lines: &[&Value]| {
            let data = lines.iter().map(|l| l.to_string()).collect::<Vec<_>>().join("\n");
            let mut items = replay_lines(data.as_bytes(), 400, Window { through: None, before: None, sidechain: false });
            feed::adopt_answers(&mut items, 0);
            items
        };
        let agent = |items: &[FeedItem]| crate::board::subagents(items).remove(0);
        assert_eq!(agent(&replayed(&[&launch[0], &launch[1]])).answer, None);
        for end in &ends {
            let items = replayed(&[&launch[0], &launch[1], end]);
            assert_eq!(items.len(), 3, "no line of its own: {items:?}");
            assert_eq!(agent(&items).answer.as_deref(), Some("It completed"));
        }
        // Any other attachment is nothing here.
        let other = serde_json::json!({"type": "attachment", "attachment": {"type": "queued_command", "commandMode": "prompt", "prompt": notice("completed")}});
        assert_eq!(replayed(&[&launch[0], &launch[1], &other, &serde_json::json!({"type": "attachment"})]).len(), 2);
    }

    #[test]
    fn a_conversation_carried_to_another_home() {
        let dir = std::env::temp_dir().join(format!("titan-carry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (a, b, c) = (ClaudeHome::at(dir.join("a")), ClaudeHome::at(dir.join("b")), ClaudeHome::at(dir.join("c")));
        let homes = [a.clone(), b.clone(), c.clone()];
        let project = Path::new("/nowhere/x.y");
        let at = |h: &ClaudeHome| h.projects_dir().join("-nowhere-x-y/s1.jsonl");
        let read = |h: &ClaudeHome| std::fs::read_to_string(at(h)).unwrap();
        assert_eq!(carry("s1", project, &homes, &b).unwrap(), Carried::Nowhere);
        assert!(holder("s1", project, &homes).is_none());
        assert!(!b.root.exists());

        std::fs::create_dir_all(at(&a).with_extension("").join("subagents")).unwrap();
        std::fs::write(at(&a), "1\n2\n").unwrap();
        std::fs::write(at(&a).with_extension("").join("subagents/w.jsonl"), "w\n").unwrap();
        std::os::unix::fs::symlink("subagents/w.jsonl", at(&a).with_extension("").join("last")).unwrap();
        assert_eq!(carry("s1", project, &homes, &b).unwrap(), Carried::Whole);
        assert_eq!(read(&b), "1\n2\n");
        assert_eq!(std::fs::read_to_string(at(&b).with_extension("").join("last")).unwrap(), "w\n");
        assert_eq!(read(&a), "1\n2\n", "copied, not moved");
        assert_eq!(std::fs::read_dir(at(&b).parent().unwrap()).unwrap().count(), 2, "nothing half copied left");

        // b went on: a's older copy changes nothing there, and back at a it
        // is carried on from where b left it.
        std::fs::write(at(&b), "1\n2\n3\n").unwrap();
        assert_eq!(carry("s1", project, &homes, &b).unwrap(), Carried::Whole, "a is only behind");
        assert_eq!(read(&b), "1\n2\n3\n");
        assert_eq!(carry("s1", project, &homes, &a).unwrap(), Carried::Whole);
        assert_eq!(read(&a), "1\n2\n3\n");

        // Two that went their own ways: what is there stays, and it says so.
        std::fs::write(at(&a), "1\n2\nother, and longer\n").unwrap();
        let split = carry("s1", project, &homes, &b).unwrap();
        assert_eq!(split, Carried::Split(at(&a)));
        assert!(split.notice(&b).unwrap().contains(&*at(&a).to_string_lossy()));
        assert_eq!((read(&a).as_str(), read(&b).as_str()), ("1\n2\nother, and longer\n", "1\n2\n3\n"));
        // Shorter, and still not the same.
        std::fs::write(at(&a), "1\nx\n").unwrap();
        assert_eq!(carry("s1", project, &homes, &b).unwrap(), Carried::Split(at(&a)));

        // A folder it can't write in: said, not passed over.
        std::fs::create_dir_all(c.projects_dir()).unwrap();
        std::fs::write(at(&c).parent().unwrap(), "in the way").unwrap();
        assert!(carry("s1", project, &homes, &c).is_err());
        assert_eq!(holder("s1", project, &homes).map(|h| &h.root), Some(&a.root), "the last to write it");
        std::fs::remove_dir_all(&dir).ok();
    }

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
