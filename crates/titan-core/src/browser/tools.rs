//! The browser tools' answers (MCP tool results), the console a pane keeps
//! for `browser_console`, and the header a snapshot starts with. Ported
//! from `BrowserSession+Tools.swift` and `BrowserTools.swift`.

use std::time::SystemTime;

use serde_json::{Value, json};

/// The browser actions that only look: they never open a pane.
pub const LOOKS_ONLY: &[&str] = &["browser_snapshot", "browser_screenshot", "browser_console"];

/// Every browser tool a pane answers.
pub const TOOLS: &[&str] = &[
    "browser_navigate",
    "browser_history",
    "browser_snapshot",
    "browser_click",
    "browser_type",
    "browser_screenshot",
    "browser_evaluate",
    "browser_console",
];

/// What looking gets when the conversation has no browser pane.
pub const NO_PANE: &str =
    "No browser pane is open for this conversation, so there is no page to read. browser_navigate opens one.";

/// An MCP tool result with one text part.
pub fn result(text: impl Into<String>, is_error: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": text.into() }], "isError": is_error })
}

pub fn error(text: impl Into<String>) -> Value {
    result(text, true)
}

/// An image and a caption.
pub fn image_result(base64: String, mime_type: &str, caption: String) -> Value {
    json!({
        "content": [
            { "type": "image", "data": base64, "mimeType": mime_type },
            { "type": "text", "text": caption },
        ],
        "isError": false,
    })
}

/// One thing the page logged.
#[derive(Clone, Debug)]
pub struct ConsoleEntry {
    pub level: String,
    pub text: String,
    pub at: SystemTime,
}

/// What the page logged, newest last, and how much Claude has been given.
#[derive(Default)]
pub struct Console {
    entries: Vec<ConsoleEntry>,
    read: usize,
}

impl Console {
    const KEEP: usize = 500;
    const LONGEST: usize = 2000;

    pub fn log(&mut self, level: &str, text: &str) {
        let text: String = text.chars().take(Self::LONGEST).collect();
        self.entries.push(ConsoleEntry { level: level.into(), text, at: SystemTime::now() });
        // Kept to the most recent; what Claude has not read yet shifts with it.
        if self.entries.len() > Self::KEEP {
            let drop = self.entries.len() - Self::KEEP;
            self.entries.drain(..drop);
            self.read = self.read.saturating_sub(drop);
        }
    }

    /// Messages not yet read, and how many of them are errors.
    pub fn unread(&self) -> (usize, usize) {
        let fresh = &self.entries[self.read..];
        (fresh.len(), fresh.iter().filter(|e| e.level == "error").count())
    }

    /// `browser_console`: what is new (or everything), marked read.
    pub fn take(&mut self, all: bool) -> Value {
        let entries = if all { &self.entries[..] } else { &self.entries[self.read..] };
        let text: Vec<String> = entries.iter().map(|e| format!("{} [{}] {}", clock(e.at), e.level, e.text)).collect();
        self.read = self.entries.len();
        if text.is_empty() {
            return result(if all { "Nothing logged." } else { "Nothing new logged." }, false);
        }
        result(text.join("\n"), false)
    }

    pub fn entries(&self) -> &[ConsoleEntry] {
        &self.entries
    }
}

/// HH:MM:SS, local time.
fn clock(at: SystemTime) -> String {
    let secs = at.duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs() as libc::time_t).unwrap_or(0);
    // SAFETY: localtime_r writes only into `tm`.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&secs, &mut tm) };
    format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec)
}

/// Where the page is, for the header of a snapshot.
pub struct PageState<'a> {
    pub title: &'a str,
    pub url: Option<&'a str>,
    pub failure: Option<&'a str>,
    /// A sign-in page the pane would not show.
    pub sign_in_offer: Option<&'a str>,
}

/// The lines a snapshot result starts with (Swift's `snapshotResult`).
pub fn snapshot_header(before: Option<&str>, page: &PageState, console: &Console) -> String {
    let mut header = Vec::new();
    if let Some(before) = before {
        header.push(before.to_string());
    }
    if let Some(failure) = page.failure {
        header.push(format!("The page did not load: {failure}"));
    }
    if let Some(offer) = page.sign_in_offer {
        let host = url::Url::parse(offer).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_else(|| "That page".into());
        header.push(format!(
            "{host} needs signing in, which this pane doesn't do. It shows the user a button to open the page in their own \
             browser; tell them, and don't ask for their password."
        ));
    }
    header.push(format!("Page: {}", if page.title.is_empty() { "(no title)" } else { page.title }));
    let shown = super::address::display(page.url);
    header.push(format!("URL: {}", if shown.is_empty() { "about:blank" } else { &shown }));
    let (fresh, errors) = console.unread();
    if fresh > 0 {
        let s = |n: usize| if n == 1 { "" } else { "s" };
        let errors = if errors > 0 { format!(", {errors} error{}", s(errors)) } else { String::new() };
        header.push(format!("Console: {fresh} new message{}{errors} (browser_console)", s(fresh)));
    }
    header.join("\n")
}

/// `browser_evaluate`'s answer from `scripts::evaluate`'s JSON: a string as
/// it is, anything else as pretty JSON with sorted keys.
pub fn describe_evaluated(json_text: &str) -> String {
    let Ok(value) = serde_json::from_str::<Value>(json_text) else { return json_text.to_string() };
    if value.get("u").is_some() {
        return "undefined".into();
    }
    match value.get("v") {
        None | Some(Value::Null) => "undefined".into(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => serde_json::to_string_pretty(other).unwrap_or_default(),
    }
}

/// The frame in `f2e7`; None for the page's own `e7`.
pub fn frame_of_ref(reference: &str) -> Option<usize> {
    let rest = reference.strip_prefix('f')?;
    let end = rest.find('e')?;
    rest[..end].parse().ok()
}

/// A tool script's `{ok, text, place, stale}` or `{error}`.
#[derive(Debug, Default, Clone)]
pub struct Answer {
    pub text: String,
    pub place: String,
    pub stale: bool,
    pub problem: Option<String>,
}

impl Answer {
    pub fn problem(text: impl Into<String>) -> Self {
        Self { problem: Some(text.into()), ..Default::default() }
    }

    /// From the JSON string `scripts::call` returns.
    pub fn parse(json_text: &str) -> Self {
        let Ok(Value::Object(body)) = serde_json::from_str::<Value>(json_text) else {
            return Self::problem("the page gave no answer");
        };
        let text = |k: &str| body.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        Self {
            text: text("text"),
            place: text("place"),
            stale: body.get("stale").and_then(Value::as_bool).unwrap_or(false),
            problem: body.get("error").and_then(Value::as_str).map(str::to_string),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn console_keeps_unread_across_trimming() {
        let mut console = Console::default();
        for i in 0..10 {
            console.log(if i % 3 == 0 { "error" } else { "log" }, &format!("m{i}"));
        }
        assert_eq!(console.unread(), (10, 4));
        let first = console.take(false);
        assert!(first["content"][0]["text"].as_str().unwrap().contains("[error] m9"));
        assert_eq!(console.unread(), (0, 0));
        assert_eq!(console.take(false)["content"][0]["text"], "Nothing new logged.");
        for i in 0..600 {
            console.log("log", &format!("n{i}"));
        }
        assert_eq!(console.entries().len(), 500);
        assert_eq!(console.unread().0, 500);
    }

    #[test]
    fn header_and_values() {
        let console = Console::default();
        let page = PageState { title: "", url: None, failure: None, sign_in_offer: Some("https://accounts.google.com/x") };
        let header = snapshot_header(Some("Clicked e1."), &page, &console);
        assert!(header.starts_with("Clicked e1.\naccounts.google.com needs signing in"));
        assert!(header.ends_with("Page: (no title)\nURL: about:blank"));
        assert_eq!(describe_evaluated(r#"{"v":"hi"}"#), "hi");
        assert_eq!(describe_evaluated(r#"{"u":true}"#), "undefined");
        // Pretty-printed. Key order is serde_json's: sorted, or as given when
        // a crate in the same build turns on preserve_order (GPUI does).
        let object = describe_evaluated(r#"{"v":{"b":1,"a":2}}"#);
        assert!(object.contains("\n  \"a\": 2"));
        assert_eq!(serde_json::from_str::<Value>(&object).unwrap(), serde_json::json!({"a": 2, "b": 1}));
        assert_eq!(frame_of_ref("f12e7"), Some(12));
        assert_eq!(frame_of_ref("e7"), None);
        assert_eq!(Answer::parse(r#"{"error":"No element"}"#).problem.as_deref(), Some("No element"));
    }
}
