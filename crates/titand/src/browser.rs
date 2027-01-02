//! The browser for titand's sessions: Chrome DevTools MCP
//! (`chrome-devtools-mcp`, from the Chrome team), a second MCP server in each
//! session's config. Each session's server starts a Chrome of its own, on
//! its first page, with a throwaway profile (`--isolated`): no session takes
//! another's tabs, nothing is signed in, and the profile is gone when that
//! Chrome closes, after a while unused (`--idleTimeout`).
//!
//! It runs as installed (`chrome-devtools-mcp` on the PATH), else through
//! `npx`. `TITAND_BROWSER=off` turns it off.

use serde_json::{Value, json};
pub use titan_core::chrome::Browser;

/// The MCP server's name, so its tools are `mcp__chrome-devtools__<tool>`.
pub const SERVER: &str = "chrome-devtools";

/// Chrome DevTools MCP as found (`Browser::find`), unless it's turned off.
pub fn find() -> Option<Browser> {
    let off = std::env::var("TITAND_BROWSER").is_ok_and(|v| v == "off" || v.is_empty());
    if off { None } else { Browser::find() }
}

/// Whether the account already gives its sessions Chrome DevTools MCP (its
/// own `chrome-devtools` server, in its `.claude.json`): then that one is
/// used, as it's set up, and none is added beside it.
pub fn account_has_it(home: &titan_core::ClaudeHome) -> bool {
    std::fs::read(home.config_file()).ok().and_then(|d| serde_json::from_slice::<Value>(&d).ok()).is_some_and(|v| v["mcpServers"][SERVER].is_object())
}

/// Adds the browser to a `--mcp-config` (or makes one).
pub fn add_to(config: Option<&str>, browser: &Browser) -> String {
    let mut v: Value = config.and_then(|c| serde_json::from_str(c).ok()).unwrap_or_else(|| json!({ "mcpServers": {} }));
    v["mcpServers"][SERVER] = browser.server();
    v.to_string()
}

/// Looking, never acting: allowed without asking.
pub const READ_ONLY: &[&str] = &[
    "mcp__chrome-devtools__list_pages",
    "mcp__chrome-devtools__take_snapshot",
    "mcp__chrome-devtools__take_screenshot",
    "mcp__chrome-devtools__list_console_messages",
    "mcp__chrome-devtools__get_console_message",
    "mcp__chrome-devtools__list_network_requests",
    "mcp__chrome-devtools__get_network_request",
];

/// Told to each session that has the browser.
pub const PROMPT: &str = "For web pages, use the chrome-devtools MCP server's tools: they drive a Chrome window of this session's own, \
opened on first use with a fresh profile (signed in to nothing, forgotten when it closes after 30 minutes unused). \
take_snapshot reads a page as text with uids to click and fill; console, network and performance tools are there for debugging. \
When a page needs the user (a sign-in, a two-factor code, a captcha), ask them to do it in that window, then read the page again. \
Titan's own browser_* tools aren't here.";

/// Told to each session when there's no browser.
pub const MISSING: &str = "There is no browser in this Titan: Chrome DevTools MCP can't run here (no Chrome, or no npx), or it's turned off. \
If a task needs web pages, say so; use curl for what needs no page.";
