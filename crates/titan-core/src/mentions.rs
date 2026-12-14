//! `@` and `@@` in the composer (Swift's `MentionSearch`, `FileIndex`,
//! `Fuzzy`, `SessionMention` and the `@@` half of `SessionExport`).
//!
//! `@`: a fuzzy list of the session folder's files and folders. Picking one
//! writes `@path` into the prompt, which Claude Code reads in itself, as
//! its own picker's mentions are. In a repository the list is what git
//! knows (tracked and untracked, without ignored files), so `node_modules`
//! and build output stay out; elsewhere a bounded walk that skips hidden
//! and heavy folders.
//!
//! `@@`: past sessions, this folder's first. Picking one writes it as
//! Markdown (prompts and replies in full, each tool call one line, output
//! left out) to `Sessions/<id>.md` in the app's support folder, 0600, and
//! mentions that file, so Claude reads the conversation.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::feed::{FeedItem, ItemKind};
use crate::session_tools::Past;

/// How many a list shows.
pub const SHOWN: usize = 8;
/// Files listed at most.
const LIMIT: usize = 50_000;
/// Folders a walk doesn't go into.
const SKIPPED: &[&str] = &["node_modules", ".build", "build", "DerivedData", "Pods", "target", "dist", ".next", "vendor", "__pycache__", ".venv", "venv"];

/// A file or folder, relative to the folder listed, `/`-separated; a folder
/// without a trailing slash.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Entry {
    pub path: String,
    pub is_dir: bool,
}

impl Entry {
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }

    pub fn parent(&self) -> &str {
        self.path.rsplit_once('/').map_or("", |(p, _)| p)
    }

    fn depth(&self) -> usize {
        self.path.matches('/').count()
    }
}

/// The folder's files and the folders holding them, folders first. Runs
/// git or walks the disk: call it off the main thread.
pub fn list(folder: &Path) -> Vec<Entry> {
    let files = git_files(folder).unwrap_or_else(|| walk(folder));
    // Folders are the files' parents, so an empty one is missing, which is
    // fine for mentioning.
    let mut folders = BTreeSet::new();
    for file in &files {
        let mut parent = file.as_str();
        while let Some((p, _)) = parent.rsplit_once('/') {
            if !folders.insert(p.to_string()) {
                break;
            }
            parent = p;
        }
    }
    let mut files = files;
    files.sort();
    folders.into_iter().map(|path| Entry { path, is_dir: true }).chain(files.into_iter().map(|path| Entry { path, is_dir: false })).collect()
}

fn git_files(folder: &Path) -> Option<Vec<String>> {
    let out = crate::worktree::git(&["ls-files", "--cached", "--others", "--exclude-standard", "-z"], &folder.to_string_lossy(), false).ok()?;
    // A deleted file git still tracks is not worth offering.
    Some(out.split('\0').filter(|f| !f.is_empty()).take(LIMIT).filter(|f| folder.join(f).exists()).map(String::from).collect())
}

fn walk(folder: &Path) -> Vec<String> {
    let mut files = Vec::new();
    let mut stack = vec![(folder.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let Ok(kind) = entry.file_type() else { continue };
            let path = entry.path();
            if kind.is_dir() {
                // Deep trees (a home folder) would take too long and say little;
                // a package (an .app) is one thing, not a folder to list.
                if !SKIPPED.contains(&name.as_str()) && depth < 6 && !name.ends_with(".app") {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            if let Ok(relative) = path.strip_prefix(folder) {
                files.push(relative.to_string_lossy().into_owned());
                if files.len() >= LIMIT {
                    return files;
                }
            }
        }
    }
    files
}

/// What `@path` says for an entry: quoted when it has a space, as Claude
/// Code's own picker writes it.
pub fn mention(entry: &Entry) -> String {
    let path = if entry.is_dir { format!("{}/", entry.path) } else { entry.path.clone() };
    if path.contains(' ') { format!("@\"{path}\"") } else { format!("@{path}") }
}

/// A file mentioned by its absolute path (an `@@` session's Markdown).
pub fn mention_file(path: &Path) -> String {
    let path = path.to_string_lossy();
    if path.contains(' ') { format!("@\"{path}\"") } else { format!("@{path}") }
}

/// The `@word` being typed at the end of the draft, without the `@`, and
/// where its `@` is. An `@` inside a word (an email address) is not one,
/// nor the second `@` of `@@`.
pub fn query(draft: &str) -> Option<(&str, usize)> {
    let at = draft.rfind('@')?;
    if draft[..at].chars().next_back().is_some_and(|c| !c.is_whitespace()) {
        return None;
    }
    let word = &draft[at + 1..];
    (!word.contains(char::is_whitespace) && !word.starts_with('"')).then_some((word, at))
}

/// What follows `@@` at the end of the draft, and where the `@@` is.
pub fn session_query(draft: &str) -> Option<(&str, usize)> {
    let at = draft.rfind("@@")?;
    if draft[..at].chars().next_back().is_some_and(|c| !c.is_whitespace()) {
        return None;
    }
    let word = &draft[at + 2..];
    (!word.contains(char::is_whitespace) && !word.contains('@')).then_some((word, at))
}

/// Subsequence matching: every query letter in order. Matches at the start
/// and at word starts, and letters in a row, score higher; a prefix higher
/// still.
pub fn fuzzy(query: &str, text: &str) -> Option<i32> {
    fuzzy_match(query, text).map(|(score, _)| score)
}

/// As [`fuzzy`], with the byte ranges in `text` of the letters matched
/// (for drawing them, as the palette does).
pub fn fuzzy_match(query: &str, text: &str) -> Option<(i32, Vec<std::ops::Range<usize>>)> {
    let q: Vec<char> = query.to_lowercase().chars().collect();
    if q.is_empty() {
        return Some((0, Vec::new()));
    }
    // Lowercased letter by letter, so each keeps its place in `text`.
    let t: Vec<(char, std::ops::Range<usize>)> =
        text.char_indices().map(|(at, c)| (c.to_lowercase().next().unwrap_or(c), at..at + c.len_utf8())).collect();
    let (mut score, mut qi, mut previous) = (0i32, 0usize, -2i64);
    let mut matched = Vec::new();
    for (ti, (c, range)) in t.iter().enumerate() {
        if qi == q.len() {
            break;
        }
        if *c != q[qi] {
            continue;
        }
        let word_start = ti == 0 || matches!(t[ti - 1].0, ' ' | '-' | '_' | '/' | '.' | '(');
        score += 1 + if word_start { 8 } else { 0 } + if ti as i64 == previous + 1 { 5 } else { 0 } + if ti == 0 { 10 } else { 0 };
        previous = ti as i64;
        qi += 1;
        matched.push(range.clone());
    }
    if qi < q.len() {
        return None;
    }
    if text.to_lowercase().starts_with(&query.to_lowercase()) {
        score += 30;
    }
    Some((score - t.len() as i32 / 10, matched))
}

/// Best first. With nothing typed yet, the folder's top level, folders
/// first. A name match beats one spread across the path; a query with a
/// slash matches paths only.
pub fn rank(entries: &[Entry], query: &str) -> Vec<Entry> {
    if query.is_empty() {
        return entries.iter().filter(|e| e.depth() == 0).take(SHOWN).cloned().collect();
    }
    let by_path = query.contains('/');
    let mut scored: Vec<(&Entry, i32)> = entries
        .iter()
        .filter_map(|e| {
            let name = if by_path { None } else { fuzzy(query, e.name()).map(|s| s + 25) };
            let path = fuzzy(query, &e.path);
            name.into_iter().chain(path).max().map(|s| (e, s))
        })
        .collect();
    scored.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.path.len().cmp(&b.0.path.len())));
    scored.into_iter().take(SHOWN).map(|(e, _)| e.clone()).collect()
}

/// The draft with its `@word` replaced by the entry's mention.
pub fn insert(entry: &Entry, draft: &str) -> String {
    match query(draft) {
        Some((_, at)) => format!("{}{} ", &draft[..at], mention(entry)),
        None => draft.to_string(),
    }
}

/// The draft with its `@@word` replaced by a mention of `file`.
pub fn insert_session(file: &Path, draft: &str) -> String {
    match session_query(draft) {
        Some((_, at)) => format!("{}{} ", &draft[..at], mention_file(file)),
        None => draft.to_string(),
    }
}

/// A past session's folder's name, as the list shows it.
pub fn project_name(past: &Past) -> &str {
    past.project.rsplit('/').find(|p| !p.is_empty()).unwrap_or(&past.project)
}

/// `@@`'s list: this folder's first, newest first; with a query, by fuzzy
/// match on the title and the folder's name. Never the session asking, nor
/// one without a title.
pub fn rank_sessions(sessions: &[Past], query: &str, folder: Option<&str>, excluding: Option<&str>) -> Vec<Past> {
    let candidates: Vec<&Past> = sessions.iter().filter(|p| Some(p.id.as_str()) != excluding && p.summary.is_some()).collect();
    if query.is_empty() {
        let here = candidates.iter().filter(|p| Some(p.project.as_str()) == folder);
        let elsewhere = candidates.iter().filter(|p| Some(p.project.as_str()) != folder);
        return here.chain(elsewhere).take(SHOWN).map(|p| (*p).clone()).collect();
    }
    let mut scored: Vec<(&Past, i32)> = candidates
        .into_iter()
        .filter_map(|p| {
            let title = fuzzy(query, p.summary.as_deref().unwrap_or("")).map(|s| s + 10);
            let project = fuzzy(query, project_name(p));
            let score = title.into_iter().chain(project).max()?;
            Some((p, score + if Some(p.project.as_str()) == folder { 5 } else { 0 }))
        })
        .collect();
    scored.sort_by(|a, b| b.1.cmp(&a.1).then(b.0.modified.cmp(&a.0.modified)));
    scored.into_iter().take(SHOWN).map(|(p, _)| p.clone()).collect()
}

/// A conversation as Markdown: prompts and replies in full, each tool call
/// one line, its output left out, so a long session still reads as the
/// conversation it was (Swift's `SessionExport.markdown`).
pub fn markdown(items: &[FeedItem], title: Option<&str>, folder: Option<&str>, id: Option<&str>) -> String {
    markdown_with(items, title, folder, id, false)
}

/// As `markdown`, and with `pictures` the pictures in it as images to show:
/// what the person attached to a message, under it, and what a tool handed
/// back, under its call; each a file in a private folder (`save_picture`).
/// For a reader on this Mac; not what goes to Claude or someone else.
pub fn markdown_with(items: &[FeedItem], title: Option<&str>, folder: Option<&str>, id: Option<&str>, pictures: bool) -> String {
    let mut out = format!("# {}\n\n", title.filter(|t| !t.is_empty()).unwrap_or("Claude session"));
    let mut about = Vec::new();
    if let Some(folder) = folder {
        about.push(format!("Folder: `{folder}`"));
    }
    if let Some(id) = id {
        about.push(format!("Session: `{id}`"));
    }
    if !about.is_empty() {
        out += &format!("{}\n\n", about.join(" · "));
    }
    let one_line = |text: &str| {
        let line = text.lines().next().unwrap_or("");
        if line.chars().count() > 200 { format!("{}…", line.chars().take(200).collect::<String>()) } else { line.to_string() }
    };
    // Tool calls in a row are one list, under the reply they belong to.
    let mut in_tools = false;
    for item in items {
        let mut section = |heading: &str, text: &str, out: &mut String| {
            if in_tools {
                out.push('\n');
                in_tools = false;
            }
            *out += &format!("## {heading}\n\n{}\n\n", text.trim());
        };
        match &item.kind {
            ItemKind::User(text) if !text.is_empty() || (pictures && !item.attachments.is_empty()) => {
                section("You", text, &mut out);
                if pictures {
                    for path in attached_pictures(item) {
                        out += &format!("![]({})\n\n", picture_link(&path));
                    }
                }
            }
            ItemKind::Assistant(text) if !text.trim().is_empty() => section("Claude", text, &mut out),
            ItemKind::Tool { name, summary, .. } => {
                let what = item.tool_description.as_deref().unwrap_or(summary);
                out += &format!("- {name}{}\n", if what.is_empty() { String::new() } else { format!(": {}", one_line(what)) });
                in_tools = true;
            }
            ItemKind::ToolResult { .. } if pictures && !item.pictures.is_empty() => {
                if in_tools {
                    out.push('\n');
                    in_tools = false;
                }
                for path in &item.pictures {
                    out += &format!("![]({})\n\n", picture_link(path));
                }
            }
            ItemKind::Notice(text) => {
                if in_tools {
                    out.push('\n');
                    in_tools = false;
                }
                out += &format!("_{}_\n\n", one_line(text));
            }
            _ => {}
        }
    }
    format!("{}\n", out.trim())
}

/// The pictures attached to a message, as files: an image sent whole saved
/// once (`save_picture`), a file attached that is a picture as it is.
fn attached_pictures(item: &FeedItem) -> Vec<String> {
    use crate::feed::Attachment;
    item.attachments
        .iter()
        .filter_map(|a| match a {
            Attachment::Image { base64, media_type, .. } => {
                crate::feed::save_picture(&serde_json::json!({ "type": "base64", "data": base64, "media_type": media_type }))
            }
            Attachment::File(path) if is_picture(path) && Path::new(path).is_file() => Some(path.clone()),
            _ => None,
        })
        .collect()
}

fn is_picture(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".gif", ".webp"].iter().any(|e| lower.ends_with(e))
}

/// A path as a Markdown link target: spaces and brackets escaped.
fn picture_link(path: &str) -> String {
    path.replace(' ', "%20").replace('(', "%28").replace(')', "%29")
}

/// Where `@@` writes the sessions it mentions, one file each, rewritten
/// with each mention so it has the latest of the conversation.
pub fn sessions_folder() -> PathBuf {
    crate::paths::support_dir().join("Sessions")
}

/// A past session written for a mention; None when its transcript is gone
/// or empty. Reads the whole transcript: off the main thread.
pub fn write_session(past: &Past) -> Option<PathBuf> {
    let items = crate::transcript::replay(&past.path, usize::MAX, None);
    if items.is_empty() {
        return None;
    }
    let text = markdown(&items, past.summary.as_deref(), Some(&past.project), Some(&past.id));
    let folder = sessions_folder();
    std::fs::create_dir_all(&folder).ok()?;
    let file = folder.join(format!("{}.md", past.id));
    write_private(&text, &file).ok()?;
    Some(file)
}

/// Written as the person's own: 0600, so other accounts on this Mac can't
/// read a transcript.
fn write_private(text: &str, file: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let temp = file.with_extension(format!("md.{}", std::process::id()));
    {
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&temp)?;
        std::io::Write::write_all(&mut f, text.as_bytes())?;
    }
    std::fs::rename(&temp, file)
}

/// "2 h ago", "3 d ago": how long since a session was last used.
pub fn ago(time: SystemTime) -> String {
    let secs = SystemTime::now().duration_since(time).map(|d| d.as_secs()).unwrap_or(0);
    match secs {
        0..60 => "now".into(),
        60..3600 => format!("{} min ago", secs / 60),
        3600..86_400 => format!("{} h ago", secs / 3600),
        _ => format!("{} d ago", secs / 86_400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(paths: &[(&str, bool)]) -> Vec<Entry> {
        paths.iter().map(|(p, d)| Entry { path: p.to_string(), is_dir: *d }).collect()
    }

    #[test]
    fn fuzzy_match_gives_the_letters_matched() {
        let (_, ranges) = fuzzy_match("sr", "Split Right").unwrap();
        assert_eq!(ranges, vec![0..1, 6..7]);
        // Byte ranges, past a letter wider than one byte.
        let (_, ranges) = fuzzy_match("éb", "Café bar").unwrap();
        assert_eq!(ranges, vec![3..5, 6..7]);
        assert!(fuzzy_match("zz", "Split Right").is_none());
        assert_eq!(fuzzy("sr", "Split Right"), fuzzy_match("sr", "Split Right").map(|m| m.0));
    }

    #[test]
    fn queries() {
        assert_eq!(query("look at @src/ma"), Some(("src/ma", 8)));
        assert_eq!(query("@"), Some(("", 0)));
        assert_eq!(query("mail me@example.com"), None);
        assert_eq!(query("@a b"), None);
        assert_eq!(query("see @@sess"), None, "the second @ of @@ is not a file mention");
        assert_eq!(session_query("see @@sess"), Some(("sess", 4)));
        assert_eq!(session_query("x@@y"), None);
        assert_eq!(session_query("@@a b"), None);
    }

    #[test]
    fn pictures_show_only_when_asked() {
        use crate::feed::Attachment;
        // A 1x1 PNG.
        let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
        let mut asked = FeedItem::new(ItemKind::User("what is this?".into()));
        asked.attachments.push(Attachment::Image { name: "shot.png".into(), base64: png.into(), media_type: "image/png".into() });
        let call = FeedItem::new(ItemKind::Tool { id: "t1".into(), name: "Read".into(), summary: "/tmp/a b.png".into() });
        let mut result = FeedItem::new(ItemKind::ToolResult { tool_id: "t1".into(), text: String::new(), is_error: false });
        result.pictures.push("/tmp/a b (1).png".into());
        let items = [asked, call, result, FeedItem::new(ItemKind::Assistant("A screenshot.".into()))];
        let plain = markdown(&items, None, None, None);
        assert!(!plain.contains("!["), "no pictures unless asked: {plain}");
        let with = markdown_with(&items, None, None, None, true);
        let attached = with.split("## You\n\nwhat is this?\n\n![](").nth(1).expect("the attached picture under its message");
        assert!(std::path::Path::new(attached.split(')').next().unwrap()).is_file(), "saved to a file: {with}");
        assert!(with.contains("- Read: /tmp/a b.png\n\n![](/tmp/a%20b%20%281%29.png)\n\n## Claude"), "a tool's picture under its call, escaped: {with}");
    }

    #[test]
    fn ranking() {
        let list = entries(&[("src", true), ("src/main.rs", false), ("src/domain/main_window.rs", false), ("README.md", false), ("docs/a b.md", false)]);
        assert_eq!(rank(&list, "").iter().map(|e| e.path.as_str()).collect::<Vec<_>>(), ["src", "README.md"]);
        assert_eq!(rank(&list, "main")[0].path, "src/main.rs");
        assert_eq!(rank(&list, "src/d")[0].path, "src/domain/main_window.rs");
        assert!(rank(&list, "zzz").is_empty());
        assert_eq!(insert(&list[1], "read @ma"), "read @src/main.rs ");
        assert_eq!(insert(&list[0], "in @sr"), "in @src/ ");
        assert_eq!(insert(&list[4], "@a"), "@\"docs/a b.md\" ");
        assert!(fuzzy("mr", "main.rs").is_some() && fuzzy("rm", "main").is_none());
    }

    #[test]
    fn folders_and_a_walk() {
        let dir = std::env::temp_dir().join(format!("titan-mentions-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src/inner")).unwrap();
        std::fs::create_dir_all(dir.join("node_modules/x")).unwrap();
        std::fs::create_dir_all(dir.join(".hidden")).unwrap();
        for f in ["src/inner/a.rs", "node_modules/x/b.js", ".hidden/c", "top.txt"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        let listed: Vec<String> = list(&dir).into_iter().map(|e| format!("{}{}", e.path, if e.is_dir { "/" } else { "" })).collect();
        assert_eq!(listed, ["src/", "src/inner/", "src/inner/a.rs", "top.txt"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn sessions() {
        let past = |id: &str, project: &str, summary: Option<&str>, age: u64| Past {
            id: id.into(),
            path: PathBuf::new(),
            project: project.into(),
            summary: summary.map(String::from),
            modified: SystemTime::now() - std::time::Duration::from_secs(age),
            home: crate::ClaudeHome::default_root(),
        };
        let all = vec![past("a", "/p/other", Some("Fix the build"), 10), past("b", "/p/here", Some("Port find"), 20), past("me", "/p/here", Some("This one"), 0), past("c", "/p/here", None, 5)];
        let ids = |v: Vec<Past>| v.into_iter().map(|p| p.id).collect::<Vec<_>>();
        assert_eq!(ids(rank_sessions(&all, "", Some("/p/here"), Some("me"))), ["b", "a"]);
        assert_eq!(ids(rank_sessions(&all, "build", Some("/p/here"), Some("me"))), ["a"]);
        assert_eq!(ids(rank_sessions(&all, "other", None, None)), ["a"]);
        assert_eq!(insert_session(Path::new("/s/x y.md"), "use @@fi"), "use @\"/s/x y.md\" ");
    }

    #[test]
    fn markdown_reads_as_the_conversation() {
        let mut tool = FeedItem::new(ItemKind::Tool { id: "t".into(), name: "Bash".into(), summary: "cargo test".into() });
        tool.tool_description = Some("Run the tests".into());
        let items = vec![
            FeedItem::new(ItemKind::User("Fix it".into())),
            tool,
            FeedItem::new(ItemKind::ToolResult { tool_id: "t".into(), text: "lots of output".into(), is_error: false }),
            FeedItem::new(ItemKind::Assistant("Done.".into())),
        ];
        let md = markdown(&items, Some("Fixing"), Some("/p"), Some("abc"));
        assert_eq!(md, "# Fixing\n\nFolder: `/p` · Session: `abc`\n\n## You\n\nFix it\n\n- Bash: Run the tests\n\n## Claude\n\nDone.\n");
    }
}
