//! The feed's items, and turning Claude's message JSON into them (Swift's
//! `FeedItem` and `FeedParsing`).
//!
//! The same shapes arrive live (stream-json) and from transcripts. The one
//! difference: live, a `user` message is a tool result; in a transcript it
//! is also the person's own turn.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use serde_json::{Map, Value, json};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// Ids are unique in the process, so a view can key rows by them.
pub fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::large_enum_variant, reason = "the large variants are rare; boxing them would touch every match")]
pub enum ItemKind {
    User(String),
    Assistant(String),
    Thinking(String),
    Tool { id: String, name: String, summary: String },
    ToolResult { tool_id: String, text: String, is_error: bool },
    Notice(String),
    /// Claude Code has never been trusted for this folder.
    TrustRequest(String),
    /// A turn ended with tools denied because of the permission mode.
    PermissionDenied { tools: Vec<String>, mode: crate::session::PermissionMode },
    /// Auto mode's classifier refused an action; the person may allow it.
    AutoBlocked(BlockedAction),
    /// Claude is waiting for an allow or deny.
    PermissionRequest(PermissionRequest),
    /// A page Claude wrote or opened (HTML, SVG), shown in the feed: its
    /// absolute path. One per page, where it was last written.
    Preview(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Attachment {
    /// A file or folder Claude reads from disk.
    File(String),
    /// Text pasted too long for the input, sent whole as its own block.
    Text(String),
    /// Encoded image bytes, base64, with their media type; Claude sees
    /// them directly. `name` is what the person dropped or pasted.
    Image { name: String, base64: String, media_type: String },
}

impl Attachment {
    pub fn label(&self) -> String {
        match self {
            Attachment::File(path) => path.rsplit('/').next().unwrap_or(path).to_string(),
            Attachment::Text(text) => format!("Pasted text · {} lines", text.lines().count()),
            Attachment::Image { name, .. } => name.clone(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct FeedItem {
    pub id: u64,
    pub kind: ItemKind,
    /// Bumped when the item changes in place (a prompt answered), so a view
    /// knows to lay it out again.
    pub rev: u32,
    pub at: SystemTime,
    pub attachments: Vec<Attachment>,
    /// A tool call: what it is for, in Claude's words (Bash's `description`).
    pub tool_description: Option<String>,
    /// A Bash call: its command as Claude wrote it, lines and all, for
    /// copying (the summary is one line).
    pub command: Option<String>,
    /// A reply: Claude Code's id for its message, where a fork branches off.
    pub message_id: Option<String>,
    /// A tool call on one file (Read, Write, Edit): its path, for its row
    /// to open.
    pub file: Option<String>,
    /// An Agent call: the kind of subagent it starts (`general-purpose`,
    /// `Explore`). Its line in the feed stands for all the subagent does.
    pub subagent: Option<String>,
    /// A subagent's own (its task, what it says, its tool calls, and the
    /// answer it hands back): the id of the Agent call it ran under. Not
    /// part of the conversation with the person, so not a row of the feed.
    pub parent: Option<String>,
    /// A tool result: the pictures it handed back (a screenshot, a PNG it
    /// read), each saved once to a private folder (`save_picture`), so a
    /// view that can draw pictures shows them from their path.
    pub pictures: Vec<String>,
}

impl FeedItem {
    pub fn new(kind: ItemKind) -> Self {
        Self {
            id: next_id(),
            kind,
            rev: 0,
            at: SystemTime::now(),
            attachments: Vec::new(),
            tool_description: None,
            command: None,
            message_id: None,
            file: None,
            subagent: None,
            parent: None,
            pictures: Vec::new(),
        }
    }

    pub fn notice(text: impl Into<String>) -> Self {
        Self::new(ItemKind::Notice(text.into()))
    }

    /// A tool call's line as drawn: its description, else its summary.
    pub fn tool_line(&self) -> Option<&str> {
        match &self.kind {
            ItemKind::Tool { summary, .. } => Some(self.tool_description.as_deref().unwrap_or(summary)),
            _ => None,
        }
    }

    /// Folded into a run of steps between two things Claude said: tool
    /// calls, their output, thinking, and prompts already answered.
    pub fn is_step(&self) -> bool {
        match &self.kind {
            // A worker started gets a card of its own, not a fold.
            ItemKind::Tool { name, .. } if crate::hooks::get().is_card_tool(name) => false,
            // A subagent gets a line of its own, for all it does.
            ItemKind::Tool { .. } if self.subagent.is_some() => false,
            ItemKind::Tool { .. } | ItemKind::ToolResult { .. } | ItemKind::Thinking(_) => true,
            ItemKind::PermissionRequest(r) => r.status != RequestStatus::Pending,
            _ => false,
        }
    }
}

/// The tools that start a subagent.
pub const SUBAGENT_TOOLS: [&str; 2] = ["Agent", "Task"];
/// The tool that runs a workflow, always in the background.
pub const WORKFLOW_TOOL: &str = "Workflow";

/// The answers subagents handed back, among `items[from..]`, put under
/// their calls: a result whose call is a subagent's is the subagent's own.
pub fn adopt_answers(items: &mut [FeedItem], from: usize) {
    for at in from..items.len() {
        let ItemKind::ToolResult { tool_id, .. } = &items[at].kind else { continue };
        if items[at].parent.is_some() || tool_id.is_empty() {
            continue;
        }
        let call = items[..at].iter().rev().find(|i| matches!(&i.kind, ItemKind::Tool { id, .. } if id == tool_id));
        if call.is_some_and(|c| c.subagent.is_some()) {
            items[at].parent = Some(tool_id.clone());
        }
    }
}

/// What an Agent call in the background gets back at once: only that it
/// was launched. Its answer comes when it ends, as a notice (`end_task`).
const LAUNCHED: &str = "Async agent launched";

/// Whether an Agent call's result says only that it was launched.
pub fn is_launch(result: &str) -> bool {
    result.trim_start().starts_with(LAUNCHED)
}

/// The id Claude Code gave the task launched, from the launch's words.
pub fn launched_task(result: &str) -> Option<String> {
    let id: String = result.split_once("agentId:")?.1.trim_start().chars().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-')).collect();
    (!id.is_empty()).then_some(id)
}

/// The end of a task that ran in the background, from the
/// `<task-notification>` Claude Code puts in the conversation. Not a
/// published format: what it doesn't say is left out.
#[derive(Clone, Debug, PartialEq)]
pub struct TaskEnd {
    /// The call that started it, or the one that told it to go on.
    pub call: String,
    /// The id its launch gave it.
    pub task: Option<String>,
    /// What it handed back, else the notice's own summary.
    pub text: String,
    /// It ended any way but `completed`.
    pub failed: bool,
}

/// Whether `text` is Claude Code's notice that a background task ended.
pub fn is_task_notice(text: &str) -> bool {
    text.trim_start().starts_with("<task-notification>")
}

/// Whether an end says only that the agent's report went to its caller in
/// a message of its own.
fn is_handed_over(answer: &str) -> bool {
    answer.starts_with("This agent's report was delivered to you as a message")
}

/// The end a notice tells of; none when it isn't one, or names no call.
pub fn task_end(text: &str) -> Option<TaskEnd> {
    if !is_task_notice(text) {
        return None;
    }
    // The answer is anyone's text, tags and all: the notice's own fields
    // are before it, and it goes on to the last closing tag.
    let (head, answer) = match text.split_once("<result>") {
        Some((head, rest)) => (head, rest.rsplit_once("</result>").map_or(rest, |(answer, _)| answer).trim()),
        None => (text, ""),
    };
    let call = inner("tool-use-id", head).filter(|c| !c.is_empty())?;
    let text = if answer.is_empty() || is_handed_over(answer) { inner("summary", head).unwrap_or_default() } else { answer.to_string() };
    let failed = inner("status", head).is_some_and(|s| s != "completed");
    let task = inner("task-id", head).filter(|t| !t.is_empty());
    Some(TaskEnd { call, task, text, failed })
}

/// The notice `text` put with the call it ends, as that call's result: an
/// Agent's or a Workflow's only (a background command's is nobody's row).
/// A task told to go on ends again, and its latest end counts. False when
/// nothing was added.
pub fn end_task(items: &mut Vec<FeedItem>, text: &str) -> bool {
    task_end(text).is_some_and(|end| put_end(items, end))
}

/// The same from the stream, which tells it as an event of its own.
pub fn end_task_told(items: &mut Vec<FeedItem>, event: &Value) -> bool {
    let word = |key: &str| event[key].as_str().unwrap_or_default().to_string();
    let task = Some(word("task_id")).filter(|t| !t.is_empty());
    let end = TaskEnd { call: word("tool_use_id"), task, text: word("summary"), failed: event["status"].as_str().is_some_and(|s| s != "completed") };
    put_end(items, end)
}

fn put_end(items: &mut Vec<FeedItem>, end: TaskEnd) -> bool {
    let Some(call) = ended_call(items, &end) else { return false };
    let text = if is_handed_over(&end.text) { last_words(items, &call) } else { end.text };
    let mut result = FeedItem::new(ItemKind::ToolResult { tool_id: call.clone(), text, is_error: end.failed });
    result.parent = Some(call);
    items.push(result);
    true
}

/// The last thing the agent of `call` said.
fn last_words(items: &[FeedItem], call: &str) -> String {
    let said = items.iter().rev().find_map(|i| match &i.kind {
        ItemKind::Assistant(text) if i.parent.as_deref() == Some(call) && !text.trim().is_empty() => Some(text.clone()),
        _ => None,
    });
    said.unwrap_or_else(|| "Its report went to the session".into())
}

/// The call an end belongs to. An agent told to go on (SendMessage) ends
/// naming that call: its task's id leads to the one that launched it.
fn ended_call(items: &[FeedItem], end: &TaskEnd) -> Option<String> {
    let results = || {
        items.iter().filter_map(|i| match &i.kind {
            ItemKind::ToolResult { tool_id, text, .. } => Some((tool_id, text)),
            _ => None,
        })
    };
    let named = items.iter().find_map(|i| match &i.kind {
        ItemKind::Tool { id, name, .. } if *id == end.call => Some((i.subagent.is_some(), name == WORKFLOW_TOOL)),
        _ => None,
    });
    match named {
        Some((_, true)) => Some(end.call.clone()),
        // One its caller waited for has its answer already.
        Some((true, _)) => {
            let mut own = results().filter(|(id, _)| **id == end.call).peekable();
            (own.peek().is_none() || own.any(|(_, text)| is_launch(text))).then(|| end.call.clone())
        }
        _ => {
            let task = end.task.as_deref()?;
            results().find(|(_, text)| is_launch(text) && launched_task(text).as_deref() == Some(task)).map(|(id, _)| id.clone())
        }
    }
}

/// Items from one message. `message_id`: the entry's `uuid`, kept on replies.
pub fn items_from_message(message: &Value, role: &str, message_id: Option<&str>) -> Vec<FeedItem> {
    let reply = |text: &str| {
        let mut item = FeedItem::new(ItemKind::Assistant(text.to_string()));
        item.message_id = message_id.map(String::from);
        item
    };
    if let Some(text) = message["content"].as_str() {
        if text.trim().is_empty() {
            return Vec::new();
        }
        return if role == "user" { user_items(text) } else { vec![reply(text)] };
    }
    let Some(blocks) = message["content"].as_array() else { return Vec::new() };
    let mut items = Vec::new();
    let mut images = Vec::new();
    for block in blocks {
        match block["type"].as_str() {
            Some("image") if role == "user" => {
                if let Some(image) = image_of(block) {
                    images.push(image);
                }
            }
            Some("text") => {
                let text = block["text"].as_str().unwrap_or("");
                if text.trim().is_empty() {
                    continue;
                }
                if role == "user" {
                    items.extend(user_items(text));
                } else {
                    items.push(reply(text));
                }
            }
            Some("thinking") => {
                let text = block["thinking"].as_str().unwrap_or("");
                if !text.trim().is_empty() {
                    items.push(FeedItem::new(ItemKind::Thinking(text.to_string())));
                }
            }
            Some("tool_use") => {
                let input = &block["input"];
                let name = block["name"].as_str().unwrap_or("tool").to_string();
                // A worker's card is found by its name.
                let summary = if crate::hooks::get().is_card_tool(&name) {
                    input["name"].as_str().unwrap_or("").trim().to_string()
                } else {
                    summarize(input)
                };
                let mut tool = FeedItem::new(ItemKind::Tool {
                    id: block["id"].as_str().map(String::from).unwrap_or_else(|| format!("tool-{}", next_id())),
                    name,
                    summary,
                });
                if let Some(d) = input["description"].as_str().map(str::trim).filter(|d| !d.is_empty()) {
                    tool.tool_description = Some(d.replace('\n', " "));
                }
                tool.file = input["file_path"].as_str().or(input["notebook_path"].as_str()).filter(|p| p.starts_with('/')).map(String::from);
                if let ItemKind::Tool { name, .. } = &tool.kind
                    && SUBAGENT_TOOLS.contains(&name.as_str())
                {
                    tool.subagent = Some(input["subagent_type"].as_str().map(str::trim).filter(|k| !k.is_empty()).unwrap_or("general-purpose").to_string());
                }
                if let ItemKind::Tool { name, .. } = &tool.kind
                    && name == "Bash"
                {
                    tool.command = input["command"].as_str().map(str::trim).filter(|c| !c.is_empty()).map(String::from);
                }
                items.push(tool);
            }
            Some("tool_result") => {
                let mut result = FeedItem::new(ItemKind::ToolResult {
                    tool_id: block["tool_use_id"].as_str().unwrap_or("").to_string(),
                    text: flatten(&block["content"]),
                    is_error: block["is_error"].as_bool().unwrap_or(false),
                });
                if let Some(blocks) = block["content"].as_array() {
                    result.pictures = blocks.iter().filter(|b| b["type"] == "image").filter_map(|b| save_picture(&b["source"])).collect();
                }
                items.push(result);
            }
            _ => {}
        }
    }
    if !images.is_empty() {
        if let Some(first) = items.iter_mut().find(|i| matches!(i.kind, ItemKind::User(_))) {
            first.attachments = images;
        } else {
            let mut item = FeedItem::new(ItemKind::User(String::new()));
            item.attachments = images;
            items.insert(0, item);
        }
    }
    items
}

fn image_of(block: &Value) -> Option<Attachment> {
    let source = &block["source"];
    (source["type"] == "base64").then(|| Attachment::Image {
        name: "Image".into(),
        base64: source["data"].as_str().unwrap_or("").to_string(),
        media_type: source["media_type"].as_str().unwrap_or("image/png").to_string(),
    })
}

/// Where the pictures tools hand back are kept: a folder of this user's
/// own under the system's temporary folder, which macOS clears of what
/// isn't used.
fn pictures_dir() -> PathBuf {
    std::env::temp_dir().join(format!("titan-pictures-{}", unsafe { libc::getuid() }))
}

/// A base64 image (a content block's `source`) as a file, saved once: its
/// name is a hash of the data, so the same picture read again is the same
/// file. Its path; None when it isn't base64 or can't be saved.
pub fn save_picture(source: &Value) -> Option<String> {
    use base64::Engine;
    use std::hash::{Hash, Hasher};
    if source["type"] != "base64" {
        return None;
    }
    let data = source["data"].as_str().filter(|d| !d.is_empty())?;
    let ext = match source["media_type"].as_str().unwrap_or("image/png") {
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        _ => "png",
    };
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    data.hash(&mut hasher);
    let dir = pictures_dir();
    let path = dir.join(format!("{:016x}.{ext}", hasher.finish()));
    if !path.exists() {
        let bytes = base64::engine::general_purpose::STANDARD.decode(data).ok()?;
        // Only this user reads them: a screenshot can show anything.
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir);
        }
        #[cfg(not(unix))]
        let _ = std::fs::create_dir_all(&dir);
        // Whole or not at all: written aside, then moved into place.
        let part = dir.join(format!("{:016x}.{}.part", hasher.finish(), std::process::id()));
        std::fs::write(&part, bytes).ok()?;
        std::fs::rename(&part, &path).ok()?;
    }
    Some(path.to_string_lossy().into_owned())
}

/// The most of a picture sent as one, in bytes: Claude takes up to 5 MB
/// of base64, which this many bytes make.
const PICTURE_MAX: usize = 3_750_000;

/// A file given by its path (dropped on a prompt in a terminal): a
/// picture Claude sees (PNG, JPEG, GIF, WebP, up to `PICTURE_MAX`), else
/// the path, for Claude to read.
pub fn attach_path(path: &str) -> Attachment {
    use base64::Engine;
    let file = Path::new(path);
    let media_type = match file.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("png") => Some("image/png"),
        Some("jpg" | "jpeg") => Some("image/jpeg"),
        Some("gif") => Some("image/gif"),
        Some("webp") => Some("image/webp"),
        _ => None,
    };
    if let Some(media_type) = media_type
        && let Ok(bytes) = std::fs::read(file)
        && bytes.len() <= PICTURE_MAX
    {
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Image".into());
        return Attachment::Image { name, base64: base64::engine::general_purpose::STANDARD.encode(bytes), media_type: media_type.into() };
    }
    Attachment::File(path.to_string())
}

/// A person's turn from a transcript. Claude Code stores slash commands, `!`
/// commands and their output as tagged text: show what was typed and what
/// came back, and drop the notes meant for the model.
pub fn user_items(text: &str) -> Vec<FeedItem> {
    let trimmed = text.trim();
    if let Some(goal) = crate::session::handoff_goal(trimmed) {
        return vec![FeedItem::new(ItemKind::User(crate::session::handoff_command(&goal)))];
    }
    if !trimmed.starts_with('<') {
        return vec![FeedItem::new(ItemKind::User(text.to_string()))];
    }
    for tag in ["local-command-caveat", "system-reminder", "task-notification"] {
        if trimmed.starts_with(&format!("<{tag}>")) {
            return Vec::new();
        }
    }
    if let Some(name) = inner("command-name", trimmed) {
        let command = if name.starts_with('/') { name } else { format!("/{name}") };
        let args = inner("command-args", trimmed).unwrap_or_default();
        return vec![FeedItem::new(ItemKind::User(if args.is_empty() { command } else { format!("{command} {args}") }))];
    }
    if let Some(input) = inner("bash-input", trimmed) {
        let mut items = vec![FeedItem::new(ItemKind::User(format!("! {input}")))];
        items.extend(output(inner("bash-stdout", trimmed), inner("bash-stderr", trimmed)));
        return items;
    }
    let stdout = inner("local-command-stdout", trimmed);
    let stderr = inner("local-command-stderr", trimmed);
    if stdout.is_some() || stderr.is_some() {
        return output(stdout, stderr);
    }
    vec![FeedItem::new(ItemKind::User(text.to_string()))]
}

fn output(stdout: Option<String>, stderr: Option<String>) -> Vec<FeedItem> {
    let out = stdout.unwrap_or_default();
    let err = stderr.unwrap_or_default();
    let text = [out.trim(), err.trim()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join("\n");
    if text.is_empty() {
        return Vec::new();
    }
    vec![FeedItem::new(ItemKind::ToolResult { tool_id: String::new(), text, is_error: out.trim().is_empty() })]
}

fn inner(tag: &str, text: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = text.find(&open)? + open.len();
    let end = text[start..].find(&close)? + start;
    Some(text[start..end].trim().to_string())
}

/// A one-line gist of a tool call.
pub fn summarize(input: &Value) -> String {
    // `skill` first: only the Skill tool has it, and its name is the gist.
    for key in ["skill", "file_path", "command", "pattern", "path", "url", "prompt", "description"] {
        if let Some(v) = input[key].as_str().filter(|v| !v.is_empty()) {
            return v.replace('\n', " ");
        }
    }
    String::new()
}

pub fn flatten(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks.iter().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

// MARK: - Pages shown in the feed

const PREVIEW_EXTENSIONS: [&str; 3] = ["html", "htm", "svg"];

fn is_page(path: &str) -> bool {
    Path::new(path).extension().and_then(|e| e.to_str()).is_some_and(|e| PREVIEW_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// The page a tool call wrote or opened, when its file is there: a Write
/// or Edit of an `.html` or `.svg`, or a Bash `open` of one.
pub fn preview_path(tool_id: &str, items: &[FeedItem], cwd: Option<&Path>) -> Option<String> {
    let (name, summary) = items.iter().rev().find_map(|i| match &i.kind {
        ItemKind::Tool { id, name, summary } if id == tool_id => Some((name.as_str(), summary.as_str())),
        _ => None,
    })?;
    let path = match name {
        "Write" | "Edit" | "MultiEdit" => Some(summary.to_string()),
        "Bash" => opened_page(summary, cwd),
        _ => None,
    }?;
    (is_page(&path) && Path::new(&path).is_absolute() && Path::new(&path).is_file()).then_some(path)
}

/// `open page.html`, perhaps after `cd dir &&`: the page, absolute.
pub fn opened_page(command: &str, cwd: Option<&Path>) -> Option<String> {
    let mut base: Option<PathBuf> = cwd.map(Path::to_path_buf);
    for part in command.split("&&").map(str::trim) {
        let words: Vec<String> = part.split(' ').filter(|w| !w.is_empty()).map(|w| w.trim_matches(['"', '\'']).to_string()).collect();
        let Some(first) = words.first() else { continue };
        let absolute = |path: &str, base: &Option<PathBuf>| -> PathBuf {
            let expanded = match path.strip_prefix("~/") {
                Some(rest) => crate::paths::home_dir().join(rest),
                None if path == "~" => crate::paths::home_dir(),
                None => PathBuf::from(path),
            };
            if expanded.is_absolute() {
                normalize(&expanded)
            } else {
                base.as_ref().map(|b| normalize(&b.join(&expanded))).unwrap_or(expanded)
            }
        };
        if first == "cd" && words.len() > 1 {
            base = Some(absolute(&words[1], &base));
            continue;
        }
        if first == "open"
            && let Some(page) = words[1..].iter().rev().find(|w| !w.starts_with('-') && is_page(w))
        {
            return Some(absolute(page, &base).to_string_lossy().into_owned());
        }
    }
    None
}

/// `a/./b/../c` → `a/c`, without touching the disk.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// One card per page, at its latest version: a page written again moves to
/// the bottom rather than piling up copies.
pub fn place_preview(path: String, items: &mut Vec<FeedItem>) {
    items.retain(|i| !matches!(&i.kind, ItemKind::Preview(p) if *p == path));
    items.push(FeedItem::new(ItemKind::Preview(path)));
}

/// Pages for the tool results among `items[from..]`, placed after them.
pub fn place_previews(items: &mut Vec<FeedItem>, from: usize, cwd: Option<&Path>) {
    let results: Vec<String> = items[from.min(items.len())..]
        .iter()
        .filter_map(|i| match &i.kind {
            ItemKind::ToolResult { tool_id, is_error: false, .. } => Some(tool_id.clone()),
            _ => None,
        })
        .collect();
    for tool_id in results {
        if let Some(path) = preview_path(&tool_id, items, cwd) {
            place_preview(path, items);
        }
    }
}

/// A replayed conversation's pages, where they were last written.
pub fn with_previews(items: Vec<FeedItem>, cwd: Option<&Path>) -> Vec<FeedItem> {
    let mut result: Vec<FeedItem> = Vec::with_capacity(items.len());
    for item in items {
        let tool_id = match &item.kind {
            ItemKind::ToolResult { tool_id, is_error: false, .. } => Some(tool_id.clone()),
            _ => None,
        };
        result.push(item);
        if let Some(tool_id) = tool_id
            && let Some(path) = preview_path(&tool_id, &result, cwd)
        {
            place_preview(path, &mut result);
        }
    }
    result
}

/// "Conversation compacted: 31k → 2.3k tokens", and whether Claude did it on its own.
pub fn compact_notice(metadata: &Value) -> String {
    fn short(n: i64) -> String {
        if n >= 10_000 {
            format!("{}k", n / 1000)
        } else if n >= 1000 {
            format!("{:.1}k", n as f64 / 1000.)
        } else {
            n.to_string()
        }
    }
    let mut text = "Conversation compacted".to_string();
    if let (Some(before), Some(after)) = (int(metadata, &["pre_tokens", "preTokens"]), int(metadata, &["post_tokens", "postTokens"])) {
        text += &format!(": {} → {} tokens", short(before), short(after));
    }
    if metadata["trigger"] == "auto" {
        text += ", automatically as the context filled";
    }
    text
}

/// A number under either spelling: the stream's snake case or the transcript's camel case.
pub fn int(map: &Value, keys: &[&str]) -> Option<i64> {
    keys.iter().find_map(|k| map[*k].as_i64())
}

/// How much of the window a reply's request filled: everything sent plus
/// what came back.
pub fn context_tokens(usage: &Value) -> Option<i64> {
    let keys = ["input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens", "output_tokens"];
    let values: Vec<i64> = keys.iter().filter_map(|k| usage[*k].as_i64()).collect();
    (!values.is_empty()).then(|| values.iter().sum())
}

// MARK: - Permission prompts

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestStatus {
    Pending,
    Allowed,
    AllowedAlways,
    Denied,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq)]
pub struct QuestionOption {
    pub label: String,
    pub description: String,
}

/// One of AskUserQuestion's questions.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub question: String,
    pub header: String,
    pub multi_select: bool,
    pub options: Vec<QuestionOption>,
}

/// What the card shows of the input.
#[derive(Clone, Debug, PartialEq)]
pub enum Detail {
    Command(String),
    Write { path: String, content: String },
    Edit { path: String, old: String, new: String },
    Questions(Vec<Question>),
    Other(String),
}

/// Claude Code's own "don't ask again" offer.
#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    pub label: String,
    pub json: Value,
    /// Set when it switches Claude's permission mode.
    pub sets_mode: Option<String>,
}

/// One `can_use_tool` request: what Claude wants to do, and what became of it.
#[derive(Clone, Debug, PartialEq)]
pub struct PermissionRequest {
    pub id: String,
    /// What to call the tool: its display name when it has one.
    pub tool_name: String,
    /// Its name in Claude Code (`mcp__server__tool`), to decide by.
    pub tool: String,
    pub tool_use_id: Option<String>,
    pub summary: Option<String>,
    pub detail: Detail,
    pub suggestion: Option<Suggestion>,
    /// The input exactly as sent, returned unchanged on allow.
    pub input: Value,
    pub status: RequestStatus,
    /// What the person answered to AskUserQuestion, by question.
    pub answers: Option<Map<String, Value>>,
}

impl PermissionRequest {
    pub fn parse(id: &str, request: &Value) -> Option<Self> {
        let tool = request["tool_name"].as_str()?;
        let input = if request["input"].is_object() { request["input"].clone() } else { json!({}) };
        let path = input["file_path"].as_str().or(input["notebook_path"].as_str()).map(String::from);
        let detail = if let (true, Some(questions)) = (tool == "AskUserQuestion", questions_in(&input)) {
            Detail::Questions(questions)
        } else if let Some(command) = input["command"].as_str() {
            Detail::Command(command.to_string())
        } else if let (Some(path), Some(content)) = (&path, input["content"].as_str()) {
            Detail::Write { path: path.clone(), content: content.to_string() }
        } else if let (Some(path), Some(old), Some(new)) = (&path, input["old_string"].as_str(), input["new_string"].as_str()) {
            Detail::Edit { path: path.clone(), old: old.to_string(), new: new.to_string() }
        } else {
            Detail::Other(serde_json::to_string_pretty(&input).unwrap_or_default())
        };
        Some(Self {
            id: id.to_string(),
            tool_name: request["display_name"].as_str().unwrap_or(tool).to_string(),
            tool: tool.to_string(),
            tool_use_id: request["tool_use_id"].as_str().map(String::from),
            summary: request["description"].as_str().map(String::from),
            detail,
            suggestion: request["permission_suggestions"].as_array().and_then(|s| s.first()).and_then(suggestion_of),
            input,
            status: RequestStatus::Pending,
            answers: None,
        })
    }

    /// What Claude is asking to do, as a phrase: "wants to run npm test".
    pub fn request(&self) -> String {
        match &self.detail {
            Detail::Command(c) => format!("wants to run {}", clip(c, 70)),
            Detail::Write { path, .. } => format!("wants to write {}", file_name(path)),
            Detail::Edit { path, .. } => format!("wants to edit {}", file_name(path)),
            Detail::Questions(q) => format!("asks: {}", clip(q.first().map(|q| q.question.as_str()).unwrap_or("a question"), 70)),
            Detail::Other(_) => format!("wants to use {}", self.tool_name),
        }
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// First line, at most `n` characters.
pub fn clip(text: &str, n: usize) -> String {
    let line = text.lines().next().unwrap_or("").trim();
    if line.chars().count() > n {
        format!("{}…", line.chars().take(n).collect::<String>())
    } else if text.trim().lines().count() > 1 {
        format!("{line}…")
    } else {
        line.to_string()
    }
}

/// "45s", "2m 10s", "1h 3m": how long something took (Swift's
/// `Attention.duration`), for the notifications Titan and Benji post.
pub fn duration(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds % 3600 / 60, seconds % 60);
    match (h, m, s) {
        (h, 0, _) if h > 0 => format!("{h}h"),
        (h, m, _) if h > 0 => format!("{h}h {m}m"),
        (_, m, 0) if m > 0 => format!("{m}m"),
        (_, m, s) if m > 0 => format!("{m}m {s}s"),
        (_, _, s) => format!("{s}s"),
    }
}

fn questions_in(input: &Value) -> Option<Vec<Question>> {
    let raw = input["questions"].as_array()?;
    let questions: Vec<Question> = raw
        .iter()
        .filter_map(|q| {
            Some(Question {
                question: q["question"].as_str()?.to_string(),
                header: q["header"].as_str().unwrap_or("").to_string(),
                multi_select: q["multiSelect"].as_bool().unwrap_or(false),
                options: q["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|o| {
                        Some(QuestionOption {
                            label: o["label"].as_str()?.to_string(),
                            description: o["description"].as_str().unwrap_or("").to_string(),
                        })
                    })
                    .collect(),
            })
        })
        .collect();
    (!questions.is_empty()).then_some(questions)
}

/// Only the first suggestion is offered: it is the specific one.
fn suggestion_of(raw: &Value) -> Option<Suggestion> {
    let scope = match raw["destination"].as_str() {
        Some("session") => "this session",
        Some("localSettings" | "projectSettings") => "in this project",
        Some("userSettings") => "everywhere",
        _ => "",
    };
    let label = match raw["type"].as_str()? {
        "addRules" => {
            if raw["behavior"] != "allow" {
                return None;
            }
            let rule = raw["rules"].as_array()?.first()?;
            let what = rule["ruleContent"]
                .as_str()
                .map(|c| format!("`{c}`"))
                .unwrap_or_else(|| rule["toolName"].as_str().unwrap_or("this").to_string());
            format!("Always allow {what} {scope}")
        }
        "setMode" => {
            let mode = raw["mode"].as_str()?;
            let label = if mode == "acceptEdits" { format!("Allow all edits {scope}") } else { format!("Switch to {mode} {scope}") };
            return Some(Suggestion { label: label.trim_end().to_string(), json: raw.clone(), sets_mode: Some(mode.to_string()) });
        }
        "addDirectories" => {
            let dirs = raw["directories"].as_array().cloned().unwrap_or_default();
            let name = if dirs.len() == 1 { file_name(dirs[0].as_str().unwrap_or("")).to_string() } else { "these folders".into() };
            format!("Allow access to {name} {scope}")
        }
        _ => return None,
    };
    Some(Suggestion { label: label.trim_end().to_string(), json: raw.clone(), sets_mode: None })
}

// MARK: - Auto mode refusals

/// An action auto mode's classifier refused, and the rule that would allow it.
#[derive(Clone, Debug, PartialEq)]
pub struct BlockedAction {
    pub tool_name: String,
    /// The command, URL or tool, as the card shows it.
    pub what: String,
    /// The classifier's reason, e.g. "Code from External".
    pub reason: Option<String>,
    /// The rule allowing exactly this ("Bash(git push -f)").
    pub rule: String,
    /// Whether `rule` allows only what the person saw. A pattern, a domain
    /// or a whole tool covers more, so only "Allow once" is offered.
    pub exact_rule: bool,
    pub allowed: bool,
}

impl BlockedAction {
    /// None unless `result` is the classifier's refusal.
    pub fn parse(tool: &str, input: &Value, result: &str) -> Option<Self> {
        if !result.contains("auto mode classifier") {
            return None;
        }
        let (what, rule, exact_rule) = if let (true, Some(command)) = (tool == "Bash", input["command"].as_str()) {
            (command.to_string(), format!("Bash({command})"), names_only(command))
        } else if let (true, Some(url)) = (tool == "WebFetch", input["url"].as_str()) {
            match host_of(url) {
                Some(host) => (url.to_string(), format!("WebFetch(domain:{host})"), false),
                None => (tool.to_string(), tool.to_string(), false),
            }
        } else {
            (tool.to_string(), tool.to_string(), false)
        };
        Some(Self { tool_name: tool.into(), what, reason: reason_in(result), rule, exact_rule, allowed: false })
    }
}

fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let host = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?.split(':').next()?;
    (!host.is_empty()).then(|| host.to_string())
}

/// Whether a Bash rule for `command` can match nothing else.
pub fn names_only(command: &str) -> bool {
    !command.is_empty() && !command.ends_with(':') && !command.chars().any(|c| "*?[]{}()\\\n\r".contains(c))
}

/// "… Reason: [Code from External]. If you have …" → "Code from External"
fn reason_in(result: &str) -> Option<String> {
    let start = result.find("Reason: ")? + "Reason: ".len();
    let mut text = &result[start..];
    if let Some(end) = text.find(". If you have").or_else(|| text.find('\n')) {
        text = &text[..end];
    }
    let trimmed = text.trim_matches(|c: char| "[]. ".contains(c) || c.is_whitespace());
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_a_tool_hands_back_are_saved_once() {
        use base64::Engine;
        let png = b"\x89PNG\r\n\x1a\nnot really a png";
        let data = base64::engine::general_purpose::STANDARD.encode(png);
        let message = json!({"content": [{"type": "tool_result", "tool_use_id": "t1", "content": [
            {"type": "text", "text": "Took a screenshot"},
            {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": data}},
        ]}]});
        let items = items_from_message(&message, "user", None);
        assert_eq!(items.len(), 1);
        assert!(matches!(&items[0].kind, ItemKind::ToolResult { text, .. } if text == "Took a screenshot"));
        let [path] = items[0].pictures.as_slice() else { panic!("one picture: {:?}", items[0].pictures) };
        assert!(path.ends_with(".png"));
        assert_eq!(std::fs::read(path).unwrap(), png);
        // The same picture again is the same file.
        assert_eq!(items_from_message(&message, "user", None)[0].pictures, vec![path.clone()]);
        // Not base64, or a result without pictures: none.
        assert_eq!(save_picture(&json!({"type": "url", "url": "https://example.com/a.png"})), None);
        let text_only = json!({"content": [{"type": "tool_result", "tool_use_id": "t2", "content": "ok"}]});
        assert!(items_from_message(&text_only, "user", None)[0].pictures.is_empty());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(std::path::Path::new(path).parent().unwrap()).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700, "only this user reads the pictures");
        }
    }

    fn notice_of(call: &str, status: &str, rest: &str) -> String {
        format!("<task-notification>\n<task-id>t</task-id>\n<tool-use-id>{call}</tool-use-id>\n<status>{status}</status>\n<summary>Agent \"x\" {status}</summary>\n{rest}\n</task-notification>")
    }

    #[test]
    fn a_notice_ends_the_call_it_names() {
        let calls = json!({"content": [
            {"type": "tool_use", "id": "a1", "name": "Agent", "input": {"prompt": "look"}},
            {"type": "tool_use", "id": "w1", "name": "Workflow", "input": {}},
            {"type": "tool_use", "id": "b1", "name": "Bash", "input": {"command": "sleep 9"}},
        ]});
        let mut items = items_from_message(&calls, "assistant", None);
        let last = |items: &[FeedItem]| match &items.last().unwrap().kind {
            ItemKind::ToolResult { tool_id, text, is_error } => (tool_id.clone(), text.clone(), *is_error),
            other => panic!("{other:?}"),
        };
        let launch = |id: &str| FeedItem::new(ItemKind::ToolResult { tool_id: id.into(), text: "Async agent launched successfully.\nagentId: t (internal)".into(), is_error: false });
        items.push(launch("a1"));
        assert!(end_task(&mut items, &notice_of("a1", "completed", "<result>Found it.\n<status>odd</status> </result> too.</result>\n<usage><tool_uses>2</tool_uses></usage>")));
        assert_eq!(last(&items), ("a1".into(), "Found it.\n<status>odd</status> </result> too.".into(), false));
        assert_eq!(items.last().unwrap().parent.as_deref(), Some("a1"), "not a row of its own");
        // Again, by an agent told to go on: its end names the call that told
        // it, and only its task leads to the agent's own.
        assert!(end_task(&mut items, &notice_of("send", "failed", "")));
        assert_eq!(last(&items), ("a1".into(), "Agent \"x\" failed".into(), true));
        assert!(end_task(&mut items, &notice_of("w1", "completed", "<result>This agent's report was delivered to you as a message from \"t\".</result>")));
        assert_eq!(last(&items), ("w1".into(), "Agent \"x\" completed".into(), false));
        // A command's, a call not here, and what isn't whole: nothing.
        let count = items.len();
        for text in [notice_of("b1", "completed", "").replace("<task-id>t<", "<task-id>b<"), notice_of("gone", "completed", "").replace("<task-id>t<", "<task-id>g<"), "<task-notification>".into(), "<task-notification><tool-use-id>a1".into(), "a1 completed".into()] {
            assert!(!end_task(&mut items, &text), "{text}");
        }
        assert_eq!(items.len(), count);
        // Told by the stream, a report handed over is not the notice's words.
        let told = json!({"tool_use_id": "a1", "status": "completed", "summary": "This agent's report was delivered to you as a message from \"t\"."});
        assert!(end_task_told(&mut items, &told));
        assert_eq!(last(&items), ("a1".into(), "Its report went to the session".into(), false));
        let mut words = FeedItem::new(ItemKind::Assistant("All is well.".into()));
        words.parent = Some("a1".into());
        items.push(words);
        assert!(end_task_told(&mut items, &told));
        assert_eq!(last(&items).1, "All is well.");
        // One its caller waited for: its answer stands.
        let mut waited = items_from_message(&json!({"content": [
            {"type": "tool_use", "id": "a2", "name": "Agent", "input": {"prompt": "look"}},
            {"type": "tool_result", "tool_use_id": "a2", "content": "Here it is."},
        ]}), "assistant", None);
        assert!(!end_task(&mut waited, &notice_of("a2", "completed", "")));
        // The least it can say still ends it.
        assert_eq!(task_end("<task-notification><tool-use-id>a1</tool-use-id>"), Some(TaskEnd { call: "a1".into(), task: None, text: String::new(), failed: false }));
    }

    #[test]
    fn a_launch_is_not_an_answer() {
        let launch = "Async agent launched successfully. (internal)\nagentId: a16ed51 (internal ID)";
        assert!(is_launch(launch) && !is_launch("Launched it."));
        assert_eq!(launched_task(launch).as_deref(), Some("a16ed51"));
        assert_eq!(launched_task("Async agent launched. agentId: (none)"), None);
    }

    #[test]
    fn a_path_attaches_as_a_picture_or_a_file() {
        let dir = std::env::temp_dir().join(format!("titan-attach-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("shot.PNG");
        std::fs::write(&png, b"\x89PNG fake").unwrap();
        let notes = dir.join("notes.txt");
        std::fs::write(&notes, "hi").unwrap();
        let png = png.to_string_lossy().into_owned();
        match attach_path(&png) {
            Attachment::Image { name, base64, media_type } => {
                assert_eq!((name.as_str(), media_type.as_str()), ("shot.PNG", "image/png"));
                use base64::Engine;
                assert_eq!(base64::engine::general_purpose::STANDARD.decode(base64).unwrap(), b"\x89PNG fake");
            }
            other => panic!("a picture: {other:?}"),
        }
        let notes = notes.to_string_lossy().into_owned();
        assert_eq!(attach_path(&notes), Attachment::File(notes.clone()));
        // A picture too big to send whole goes as its path.
        let big = dir.join("big.jpg");
        std::fs::write(&big, vec![0u8; PICTURE_MAX + 1]).unwrap();
        let big = big.to_string_lossy().into_owned();
        assert_eq!(attach_path(&big), Attachment::File(big.clone()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn durations() {
        assert_eq!(duration(45), "45s");
        assert_eq!(duration(130), "2m 10s");
        assert_eq!(duration(120), "2m");
        assert_eq!(duration(3780), "1h 3m");
        assert_eq!(duration(7200), "2h");
    }

    #[test]
    fn blocked_action_from_classifier_refusal() {
        let result = "Permission for this action was denied by the Claude Code auto mode classifier. \
                      Reason: [Git Destructive]. If you have other tasks that don't depend on this action, continue.";
        let a = BlockedAction::parse("Bash", &json!({"command": "git push --force origin main"}), result).unwrap();
        assert_eq!(a.what, "git push --force origin main");
        assert_eq!(a.reason.as_deref(), Some("Git Destructive"));
        assert_eq!(a.rule, "Bash(git push --force origin main)");
        assert!(a.exact_rule);
        let b = BlockedAction::parse("WebFetch", &json!({"url": "https://example.com/x"}), result).unwrap();
        assert_eq!(b.rule, "WebFetch(domain:example.com)");
        assert!(!b.exact_rule);
        assert!(BlockedAction::parse("Bash", &json!({}), "some other error").is_none());
        assert!(!names_only("rm *"));
    }

    #[test]
    fn pages_written_or_opened_show_once_where_last_written() {
        let dir = std::env::temp_dir().join(format!("titan-previews-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("site")).unwrap();
        let page = dir.join("site/index.html");
        std::fs::write(&page, "<h1>hi</h1>").unwrap();
        let page = page.to_string_lossy().into_owned();
        let tool = |id: &str, name: &str, summary: &str| {
            FeedItem::new(ItemKind::Tool { id: id.into(), name: name.into(), summary: summary.into() })
        };
        let result = |id: &str, is_error: bool| FeedItem::new(ItemKind::ToolResult { tool_id: id.into(), text: String::new(), is_error });
        let items = vec![
            tool("t1", "Write", &page),
            result("t1", false),
            FeedItem::new(ItemKind::Assistant("made it".into())),
            tool("t2", "Bash", "cd site && open -a Safari index.html"),
            result("t2", false),
            tool("t3", "Write", "/nowhere/missing.html"),
            result("t3", false),
            tool("t4", "Edit", &page),
            result("t4", true),
            tool("t5", "Write", &dir.join("notes.md").to_string_lossy()),
            result("t5", false),
        ];
        let shown = with_previews(items, Some(&dir));
        let pages: Vec<usize> = shown.iter().enumerate().filter(|(_, i)| matches!(i.kind, ItemKind::Preview(_))).map(|(n, _)| n).collect();
        // One card, moved down to the Bash open's result.
        assert_eq!(pages, vec![5], "{:?}", shown.iter().map(|i| &i.kind).collect::<Vec<_>>());
        assert!(matches!(&shown[5].kind, ItemKind::Preview(p) if *p == page));
        assert_eq!(opened_page("open ~/x/../y/page.svg", None), Some(crate::paths::home_dir().join("y/page.svg").to_string_lossy().into_owned()));
        assert_eq!(opened_page("open https://example.com", None), None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_bash_call_keeps_its_command_whole() {
        let message = json!({"content": [
            {"type": "tool_use", "id": "a", "name": "Bash", "input": {"command": "cat <<'EOF' > x\nhello\nEOF", "description": "Write x"}},
            {"type": "tool_use", "id": "b", "name": "Read", "input": {"file_path": "/tmp/x"}},
        ]});
        let items = items_from_message(&message, "assistant", None);
        assert!(matches!(&items[0].kind, ItemKind::Tool { summary, .. } if summary == "cat <<'EOF' > x hello EOF"));
        assert_eq!(items[0].command.as_deref(), Some("cat <<'EOF' > x\nhello\nEOF"));
        assert_eq!(items[1].command, None);
    }

    #[test]
    fn transcript_user_text() {
        let items = user_items("<command-name>/model</command-name><command-args>haiku</command-args>");
        assert!(matches!(&items[0].kind, ItemKind::User(t) if t == "/model haiku"));
        assert!(user_items("<system-reminder>x</system-reminder>").is_empty());
        let bash = user_items("<bash-input>ls</bash-input><bash-stdout>a\nb</bash-stdout><bash-stderr></bash-stderr>");
        assert_eq!(bash.len(), 2);
    }

    #[test]
    fn permission_request_detail_and_suggestion() {
        let r = PermissionRequest::parse(
            "r1",
            &json!({"tool_name": "Bash", "input": {"command": "npm test"},
                    "permission_suggestions": [{"type": "addRules", "behavior": "allow", "destination": "localSettings",
                                                "rules": [{"toolName": "Bash", "ruleContent": "npm test"}]}]}),
        )
        .unwrap();
        assert_eq!(r.detail, Detail::Command("npm test".into()));
        assert_eq!(r.request(), "wants to run npm test");
        assert_eq!(r.suggestion.unwrap().label, "Always allow `npm test` in this project");
    }
}
