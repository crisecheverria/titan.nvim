//! What `/` offers in the composer: Claude Code's commands for the session
//! (from its `initialize` answer: built-ins, skills, plugins, custom ones)
//! and Titan's own (Swift's `SlashCommands`).

use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlashCommand {
    pub name: String,
    pub description: String,
    /// What it takes after its name, as Claude Code words it: `[issue]`.
    pub argument_hint: Option<String>,
    /// Answered by Titan, never sent to Claude.
    pub is_titans: bool,
}

fn cmd(name: &str, description: &str, hint: Option<&str>, titans: bool) -> SlashCommand {
    SlashCommand { name: name.into(), description: description.into(), argument_hint: hint.map(String::from), is_titans: titans }
}

/// Titan's own. `/diff`, `/pr` and `/plugin` come with their panes.
pub fn titans() -> Vec<SlashCommand> {
    vec![
        cmd("handoff", "A fresh session that carries on from a note of what matters in this one", Some("[goal]"), true),
        cmd("fork", "A new session that branches off this conversation, keeping its history", Some("[note]"), true),
        cmd("plugin", "Install, uninstall, enable or list Claude Code plugins (claude plugin)", Some("[install|uninstall|enable|disable|list|marketplace] [plugin@marketplace]"), true),
    ]
}

/// Answered in print mode but missing from Claude's list.
fn unlisted() -> Vec<SlashCommand> {
    vec![
        cmd("cost", "Your plan's usage: the session, the week and usage credits", None, false),
        cmd("usage", "Your plan's usage: the session, the week and usage credits", None, false),
    ]
}

/// Claude Code's `commands`, from its `initialize` response.
pub fn parse(response: &Value) -> Option<Vec<SlashCommand>> {
    let raw = response["commands"].as_array()?;
    Some(
        raw.iter()
            .filter_map(|e| {
                let name = e["name"].as_str().filter(|n| !n.is_empty())?;
                let hint = e["argumentHint"].as_str().filter(|h| !h.is_empty());
                Some(cmd(name, e["description"].as_str().unwrap_or(""), hint, false))
            })
            .collect(),
    )
}

/// Titan's own first, then Claude's by name, without repeats.
pub fn merged(claude: Vec<SlashCommand>) -> Vec<SlashCommand> {
    let mut result = titans();
    let mut rest: Vec<SlashCommand> = claude.into_iter().chain(unlisted()).collect();
    rest.sort_by(|a, b| a.name.cmp(&b.name));
    for c in rest {
        if !result.iter().any(|r| r.name == c.name) {
            result.push(c);
        }
    }
    result
}

pub const SHOWN: usize = 8;

/// The command being typed: the draft is `/word`, nothing after it.
pub fn query(draft: &str) -> Option<&str> {
    draft.strip_prefix('/').filter(|rest| !rest.contains(char::is_whitespace))
}

/// Best first: a prefix, then a subsequence match, shorter names first.
pub fn rank(commands: &[SlashCommand], query: &str) -> Vec<SlashCommand> {
    if query.is_empty() {
        return commands.iter().take(SHOWN).cloned().collect();
    }
    let q = query.to_lowercase();
    let mut scored: Vec<(i32, &SlashCommand)> = commands
        .iter()
        .filter_map(|c| {
            let name = c.name.to_lowercase();
            let score = if name.starts_with(&q) {
                100
            } else if name.contains(&q) {
                50
            } else if subsequence(&q, &name) {
                10
            } else {
                return None;
            };
            Some((score, c))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.name.len().cmp(&b.1.name.len())));
    scored.into_iter().take(SHOWN).map(|(_, c)| c.clone()).collect()
}

fn subsequence(needle: &str, hay: &str) -> bool {
    let mut chars = hay.chars();
    needle.chars().all(|n| chars.any(|h| h == n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_and_ranks() {
        let claude = parse(&serde_json::json!({"commands": [
            {"name": "compact", "description": "Compact", "argumentHint": ""},
            {"name": "clear", "description": "Clear"},
            {"name": "handoff", "description": "theirs"}]}))
        .unwrap();
        let all = merged(claude);
        assert_eq!(all[0].name, "handoff");
        assert!(all[0].is_titans);
        assert_eq!(all.iter().filter(|c| c.name == "handoff").count(), 1);
        assert_eq!(rank(&all, "cl")[0].name, "clear");
        assert_eq!(query("/com"), Some("com"));
        assert_eq!(query("/compact now"), None);
    }
}
