//! Tagging a Space's workers in its conversation.
//!
//! In a Space agent's composer, `@word` lists the Space's workers, the ones
//! still open and the ones done and closed (`Thread`s). Picking one writes
//! `@Title (worker KEY)`: the title for the person, the pane key for Claude,
//! which takes it in worker_read and worker_send. Claude tags them back as
//! a Markdown link, `[@Title](titan-worker:KEY)`, which the feed opens as a
//! click on the worker's card would.

use regex::Regex;
use std::sync::LazyLock;

use crate::mentions::{SHOWN, fuzzy, query};

/// The link scheme a tag in Claude's reply uses.
pub const SCHEME: &str = "titan-worker:";

/// A worker as `@` lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    /// Its pane key.
    pub key: String,
    pub title: String,
    /// How it is: its card's state ("working", "done"…), or "closed".
    pub state: String,
}

/// A title as a tag carries it: one line, none of the characters a tag
/// is read by.
fn clean(title: &str) -> String {
    let words: Vec<&str> = title.split(|c: char| c.is_whitespace() || matches!(c, '@' | '(' | ')' | '[' | ']')).filter(|w| !w.is_empty()).collect();
    let joined = words.join(" ");
    if joined.is_empty() { "worker".into() } else { joined.chars().take(60).collect() }
}

/// What picking a worker writes: `@Lookup (worker 3fa2b1c09d7e)`.
pub fn text(tag: &Tag) -> String {
    format!("@{} (worker {})", clean(&tag.title), tag.key)
}

/// How Claude tags one in a reply: `[@Lookup](titan-worker:3fa2b1c09d7e)`.
pub fn link(title: &str, key: &str) -> String {
    format!("[@{}]({SCHEME}{key})", clean(title))
}

/// The worker a reply's link opens, from its address.
pub fn key_of_link(url: &str) -> Option<&str> {
    let key = url.strip_prefix(SCHEME)?.trim_start_matches("//");
    (!key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')).then_some(key)
}

/// Best first; with nothing typed, as given (newest first).
pub fn rank(tags: &[Tag], query: &str) -> Vec<Tag> {
    if query.is_empty() {
        return tags.iter().take(SHOWN).cloned().collect();
    }
    let mut scored: Vec<(&Tag, i32)> = tags.iter().filter_map(|t| fuzzy(query, &t.title).map(|s| (t, s))).collect();
    scored.sort_by_key(|s| std::cmp::Reverse(s.1));
    scored.into_iter().take(SHOWN).map(|(t, _)| t.clone()).collect()
}

/// The draft with its `@word` replaced by the tag.
pub fn insert(tag: &Tag, draft: &str) -> String {
    match query(draft) {
        Some((_, at)) => format!("{}{} ", &draft[..at], text(tag)),
        None => draft.to_string(),
    }
}

/// The workers a text tags, by key, each once, in order: the person's
/// `(worker KEY)` and Claude's `titan-worker:KEY`.
pub fn tagged(text: &str) -> Vec<String> {
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(worker ([A-Za-z0-9-]+)\)|titan-worker:(?://)?([A-Za-z0-9-]+)").unwrap());
    let mut keys: Vec<String> = Vec::new();
    for c in TAG.captures_iter(text) {
        let key = c.get(1).or(c.get(2)).map(|m| m.as_str().to_string()).unwrap_or_default();
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    keys
}

/// What a Space's agent is told about tags.
pub const PROMPT: &str = "The user may tag one of this Space's workers as `@Name (worker KEY)`: KEY is that worker's id \
for worker_read and worker_send. worker_list lists the workers that are open and those done and closed; worker_read reads \
a closed one's conversation, and worker_send carries a closed one on (Titan opens it again with its conversation) rather \
than you starting a new worker for the same work. When you name a worker to the user, tag it as a link, \
`[@Name](titan-worker:KEY)`, which opens that worker when clicked.";

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(key: &str, title: &str, state: &str) -> Tag {
        Tag { key: key.into(), title: title.into(), state: state.into() }
    }

    #[test]
    fn a_tag_names_the_worker_for_both() {
        let t = tag("3fa2b1c09d7e", "Fix (dark) mode @home", "done");
        assert_eq!(text(&t), "@Fix dark mode home (worker 3fa2b1c09d7e)");
        assert_eq!(link("Lookup", "3fa2b1c09d7e"), "[@Lookup](titan-worker:3fa2b1c09d7e)");
        assert_eq!(key_of_link("titan-worker:3fa2b1c09d7e"), Some("3fa2b1c09d7e"));
        assert_eq!(key_of_link("titan-worker://abc"), Some("abc"));
        assert_eq!(key_of_link("titan-worker:../x"), None);
        assert_eq!(key_of_link("https://x"), None);
        assert_eq!(text(&tag("k", "  ", "done")), "@worker (worker k)");
    }

    #[test]
    fn picking_replaces_what_was_typed() {
        let tags = vec![tag("a1", "Lookup", "closed"), tag("b2", "Dark mode fix", "working"), tag("c3", "Release notes", "done")];
        assert_eq!(rank(&tags, "").len(), 3);
        assert_eq!(rank(&tags, "dark")[0].key, "b2");
        assert!(rank(&tags, "zzz").is_empty());
        assert_eq!(insert(&tags[1], "ask @dar"), "ask @Dark mode fix (worker b2) ");
        // Not after a word (an address).
        assert_eq!(insert(&tags[1], "mail a@sea"), "mail a@sea");
    }

    #[test]
    fn tags_are_found_in_either_form() {
        let said = "Compare @Lookup (worker a1) with [@Dark](titan-worker:b2) and again (worker a1).";
        assert_eq!(tagged(said), vec!["a1".to_string(), "b2".to_string()]);
        assert!(tagged("no tags (worker) here").is_empty());
    }
}
