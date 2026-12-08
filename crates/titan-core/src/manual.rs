//! Titan's manual, searchable: the titan_manual tool.
//!
//! What Claude needs to know about Titan (the browser pane, titan_do,
//! workers and their rules, the config) is written down once, in
//! `resources/manual/titan-gpui.md`, and found when it is needed instead of
//! riding in every system prompt. A lean pane is told only that the manual
//! is there (`profile.rs`).
//!
//! The manual is cut into parts, one per heading, and ranked with BM25 over
//! three fields (the part's title, the headings above it, its text), with a
//! few words the manual doesn't use reaching the ones it does at half
//! weight. A search answers with the best part in full and the next few by
//! title, so one call is usually enough; `id` reads any part.
//!
//! It is built into the helper (`titan-mcp`), which answers it without
//! asking Titan: it works whether or not Titan is running.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde_json::{Value, json};

use crate::control::tools::result;

pub const TOOL: &str = "titan_manual";

const TEXT: &str = include_str!("../../../resources/manual/titan-gpui.md");
const BENJI: &str = include_str!("../../../resources/manual/benji.md");

/// Which manual: Titan's, or Benji's for a session no Titan window hosts
/// (`--standalone`), whose person may have Benji alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Book {
    Titan,
    Benji,
}

impl Book {
    fn text(self) -> &'static str {
        match self {
            Book::Titan => TEXT,
            Book::Benji => BENJI,
        }
    }

    fn owner(self) -> &'static str {
        match self {
            Book::Titan => "Titan's",
            Book::Benji => "Benji's",
        }
    }
}

/// Titan's whole manual, as Markdown.
pub fn text() -> &'static str {
    TEXT
}

/// The next best parts a search names after the best one.
const ALSO: usize = 4;

#[derive(Debug)]
pub struct Part {
    /// What `id` reads it by: its headings as words, joined by `/`.
    pub id: String,
    /// The headings it stands under, its own last.
    pub path: Vec<String>,
    pub text: String,
}

impl Part {
    fn title(&self) -> &str {
        self.path.last().map(String::as_str).unwrap_or("")
    }

    fn shown(&self) -> String {
        format!("## {}  (id: {})\n\n{}", self.path.join(" › "), self.id, self.text.trim())
    }
}

/// Words that say the same thing here. A word of a group finds the others, at half weight.
const SYNONYMS: &[&[&str]] = &[
    &["worker", "subagent", "delegate", "parallel", "background", "task", "agent"],
    &["browser", "web", "page", "website", "url", "localhost", "snapshot"],
    &["pane", "split", "window", "shell", "terminal", "tab"],
    &["setting", "config", "configuration", "option", "preference"],
    &["session", "conversation", "transcript", "history", "earlier"],
    &["key", "shortcut", "keyboard", "binding"],
    &["permission", "allow", "approve", "deny", "trust"],
    &["schedule", "regularly", "recurring", "cron", "periodic", "every"],
    &["lean", "full", "profile", "prompt", "tools"],
    &["server", "dev", "run", "command", "build", "test"],
    &["report", "finished", "done", "result"],
    &["diagram", "mermaid", "chart"],
    &["face", "avatar", "look", "colour", "color", "appearance"],
];

/// Titan's manual, cut into parts.
pub fn parts() -> &'static [Part] {
    parts_of(Book::Titan)
}

/// A manual, cut into parts.
pub fn parts_of(book: Book) -> &'static [Part] {
    static TITAN: OnceLock<Vec<Part>> = OnceLock::new();
    static BENJIS: OnceLock<Vec<Part>> = OnceLock::new();
    match book {
        Book::Titan => TITAN.get_or_init(|| split(book.text())),
        Book::Benji => BENJIS.get_or_init(|| split(book.text())),
    }
}

fn slug(words: &str) -> String {
    let mut out = String::new();
    for c in words.to_lowercase().chars() {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

/// One part per heading (`#`, `##`, `###`), with the text up to the next
/// one. A heading inside a code fence is text.
fn split(text: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut path: Vec<String> = Vec::new();
    let mut body = String::new();
    let mut fenced = false;
    let flush = |path: &[String], body: &mut String, parts: &mut Vec<Part>| {
        if !path.is_empty() && !body.trim().is_empty() {
            let id = path.iter().skip(1).map(|h| slug(h)).collect::<Vec<_>>().join("/");
            let id = if id.is_empty() { slug(&path[0]) } else { id };
            parts.push(Part { id, path: path.to_vec(), text: body.trim().to_string() });
        }
        body.clear();
    };
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        let level = if fenced { 0 } else { line.chars().take_while(|c| *c == '#').count() };
        if (1..=3).contains(&level) && line[level..].starts_with(' ') {
            flush(&path, &mut body, &mut parts);
            path.truncate(level - 1);
            path.push(line[level..].trim().to_string());
            continue;
        }
        body.push_str(line);
        body.push('\n');
    }
    flush(&path, &mut body, &mut parts);
    parts
}

/// Lowercase words, a plural's `s` taken off, without the words every part has.
fn words(text: &str) -> Vec<String> {
    const COMMON: &[&str] = &["the", "a", "an", "and", "or", "of", "to", "in", "on", "is", "it", "for", "with", "how", "do", "i", "what", "be", "by", "as", "at", "that", "this", "can"];
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|w| !w.is_empty() && !COMMON.contains(w))
        .map(|w| if w.len() > 3 && w.ends_with('s') && !w.ends_with("ss") { w[..w.len() - 1].to_string() } else { w.to_string() })
        .collect()
}

/// The query's words with their weights: its own at 1, their synonyms at ½.
fn query_terms(query: &str) -> HashMap<String, f64> {
    let mut terms = HashMap::new();
    for word in words(query) {
        for group in SYNONYMS {
            if group.contains(&word.as_str()) {
                for other in group.iter() {
                    terms.entry(other.to_string()).or_insert(0.5);
                }
            }
        }
        terms.insert(word, 1.);
    }
    terms
}

/// Parts of Titan's manual by how well they answer `query`, best first.
pub fn search(query: &str) -> Vec<(&'static Part, f64)> {
    search_in(Book::Titan, query)
}

/// Parts by how well they answer `query`, best first, with their scores.
pub fn search_in(book: Book, query: &str) -> Vec<(&'static Part, f64)> {
    let parts = parts_of(book);
    // A word in the title counts three times, in the headings above twice.
    let fields: Vec<HashMap<String, f64>> = parts
        .iter()
        .map(|p| {
            let mut tf = HashMap::new();
            for (text, weight) in [(p.title().to_string(), 3.), (p.path[..p.path.len() - 1].join(" "), 2.), (p.text.clone(), 1.)] {
                for w in words(&text) {
                    *tf.entry(w).or_insert(0.) += weight;
                }
            }
            tf
        })
        .collect();
    let lengths: Vec<f64> = fields.iter().map(|f| f.values().sum()).collect();
    let average = lengths.iter().sum::<f64>() / lengths.len().max(1) as f64;
    let (k1, b) = (1.2, 0.75);
    let n = parts.len() as f64;
    let mut scored: Vec<(&Part, f64)> = parts
        .iter()
        .enumerate()
        .map(|(i, part)| {
            let score = query_terms(query)
                .iter()
                .map(|(term, weight)| {
                    let Some(&tf) = fields[i].get(term) else { return 0. };
                    let df = fields.iter().filter(|f| f.contains_key(term)).count() as f64;
                    let idf = ((n - df + 0.5) / (df + 0.5) + 1.).ln();
                    weight * idf * tf * (k1 + 1.) / (tf + k1 * (1. - b + b * lengths[i] / average))
                })
                .sum::<f64>();
            (part, score)
        })
        .filter(|(_, s)| *s > 0.)
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    scored
}

/// A part of Titan's manual by its id, or by its title.
pub fn read(id: &str) -> Option<&'static Part> {
    read_in(Book::Titan, id)
}

/// A part by its id, or by its title.
pub fn read_in(book: Book, id: &str) -> Option<&'static Part> {
    let wanted = id.trim().trim_matches('/');
    let parts = parts_of(book);
    parts.iter().find(|p| p.id == wanted).or_else(|| parts.iter().find(|p| slug(p.title()) == slug(wanted)))
}

/// What the tool answers from Titan's manual.
pub fn answer(query: Option<&str>, id: Option<&str>) -> Result<String, String> {
    answer_in(Book::Titan, query, id)
}

/// What the tool answers.
pub fn answer_in(book: Book, query: Option<&str>, id: Option<&str>) -> Result<String, String> {
    let parts = parts_of(book);
    let owner = book.owner();
    if let Some(id) = id.filter(|i| !i.trim().is_empty()) {
        return read_in(book, id).map(Part::shown).ok_or_else(|| {
            let ids: Vec<&str> = parts.iter().map(|p| p.id.as_str()).collect();
            format!("No part of the manual is called \"{id}\". Its parts: {}", ids.join(", "))
        });
    }
    let Some(query) = query.filter(|q| !q.trim().is_empty()) else {
        let titles: Vec<String> = parts.iter().map(|p| format!("- {} (id: {})", p.path.join(" › "), p.id)).collect();
        return Ok(format!("{owner} manual has these parts; search with `query`, or read one with `id`:\n{}", titles.join("\n")));
    };
    let found = search_in(book, query);
    let Some((best, _)) = found.first() else {
        return Err(format!("Nothing in {owner} manual matches \"{query}\". Try other words, or call it with no arguments for its parts."));
    };
    let mut text = best.shown();
    let others: Vec<String> = found.iter().skip(1).take(ALSO).map(|(p, _)| format!("- {} (id: {})", p.path.join(" › "), p.id)).collect();
    if !others.is_empty() {
        text.push_str(&format!("\n\nAlso in the manual (read one with `id`):\n{}", others.join("\n")));
    }
    Ok(text)
}

/// The tool, as MCP's tools/list gives it.
pub fn tool() -> Value {
    tool_for(Book::Titan)
}

/// The tool for a manual: the same name, saying what that manual covers.
pub fn tool_for(book: Book) -> Value {
    let covers = match book {
        Book::Titan => "Search Titan's manual: how Titan works and how to use its tools. Covers panes, tabs and splits, the Claude pane (permissions, model and effort, lean and full panes), the browser pane and its tools, driving Titan with titan_do and which panes agents may use, earlier sessions, workers and their reports, Spaces, the config file's settings, and keys.",
        Book::Benji => "Search Benji's manual: how Benji works and how to use its tools. Covers where a Benji sits (on a window, at home) and which window it works with, its session (folder, Claude login, lean and full, Open session in Claude Code or Claude Desktop), the terminal tools (Rex's included), reading, making and changing Word documents, Google Docs, reminders in Apple Reminders, the editor tools in Neovim and VS Code, earlier sessions, and its settings and config file.",
    };
    json!({
        "name": TOOL,
        "description": format!("{covers} With `query` (a few words): the best part in full and the next few by title. With `id`: that part. With neither: every part's title."),
        "inputSchema": {
            "type": "object",
            "properties": {
                "query": {"type": "string", "description": "What to look up, in a few words, like \"run a dev server in a pane\"."},
                "id": {"type": "string", "description": "A part's id, as a search or the list names it."}
            }
        }
    })
}

/// A titan_manual call, from Titan's manual.
pub fn call(input: &Value) -> Value {
    call_in(Book::Titan, input)
}

/// A titan_manual call.
pub fn call_in(book: Book, input: &Value) -> Value {
    match answer_in(book, input["query"].as_str(), input["id"].as_str()) {
        Ok(text) => result(text, false),
        Err(problem) => result(problem, true),
    }
}


#[cfg(test)]
mod tests {
    use super::*;
// public:
    #[test]
    fn cuts_the_manual_by_heading_and_finds_what_is_asked() {
        let reports = read("workers/reports").expect("a part under its section");
        assert_eq!(reports.path, ["Titan manual", "Workers", "Reports"]);
        let ids: std::collections::HashSet<&str> = parts().iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids.len(), parts().len(), "every id is its own");
        let top = |q: &str| search(q).first().map(|(p, _)| p.id.clone()).unwrap_or_default();
        assert_eq!(top("run a dev server where the user can watch it"), "panes");
        assert_eq!(top("a worker finished, what do I say"), "workers/reports");
        assert!(top("look up an earlier conversation").starts_with("earlier-sessions"));
        assert!(answer(None, None).unwrap().contains("(id: panes)"));
        assert_eq!(call(&json!({"id": "panes"}))["isError"], false);
    }
}
