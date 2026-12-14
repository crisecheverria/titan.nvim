//! A Claude session's parts that need nothing of Titan's. The rest of
//! `titan_core::session` comes here as it is untied (docs/benji-open-source.md).

/// What the session may do without asking. Changing it restarts the
/// process with `--resume`, so the conversation survives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionMode {
    /// Anything needing approval is asked.
    Ask,
    /// File edits go through, the rest is asked.
    AcceptEdits,
    /// Claude Code's classifier lets safe actions through and blocks risky
    /// ones, which become cards with Allow and retry. The default.
    Auto,
    /// YOLO: nothing is asked; Titan answers Allow to whatever still asks.
    Full,
}

impl PermissionMode {
    pub const ALL: [PermissionMode; 4] = [Self::Ask, Self::AcceptEdits, Self::Auto, Self::Full];

    pub fn flag(self) -> &'static str {
        match self {
            Self::Ask => "manual",
            Self::AcceptEdits => "acceptEdits",
            Self::Auto => "auto",
            Self::Full => "bypassPermissions",
        }
    }

    /// From a config file: its label or its flag, any case (`ask`, `ask
    /// first`, `manual`, `edits`, `acceptEdits`, `auto`, `yolo`, `full`…).
    pub fn parse(word: &str) -> Option<Self> {
        let word: String = word.trim().to_ascii_lowercase().chars().filter(|c| c.is_ascii_alphabetic()).collect();
        match word.as_str() {
            "ask" | "askfirst" | "manual" | "default" => Some(Self::Ask),
            "edits" | "acceptedits" => Some(Self::AcceptEdits),
            "auto" => Some(Self::Auto),
            "yolo" | "full" | "bypasspermissions" => Some(Self::Full),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Ask => "ask first",
            Self::AcceptEdits => "accept edits",
            Self::Auto => "auto",
            Self::Full => "YOLO",
        }
    }
}

#[cfg(test)]
mod mode_tests {
    use super::PermissionMode;

    #[test]
    fn modes_from_a_config_file() {
        assert_eq!(PermissionMode::parse("ask"), Some(PermissionMode::Ask));
        assert_eq!(PermissionMode::parse("Ask First"), Some(PermissionMode::Ask));
        assert_eq!(PermissionMode::parse("accept-edits"), Some(PermissionMode::AcceptEdits));
        assert_eq!(PermissionMode::parse("auto"), Some(PermissionMode::Auto));
        assert_eq!(PermissionMode::parse("YOLO"), Some(PermissionMode::Full));
        for mode in PermissionMode::ALL {
            assert_eq!(PermissionMode::parse(mode.flag()), Some(mode));
            assert_eq!(PermissionMode::parse(mode.label()), Some(mode));
        }
        assert_eq!(PermissionMode::parse("careful"), None);
    }
}

pub const CARRY_ON_GOAL: &str = "carry on with the current work";

pub fn handoff_request(goal: &str) -> String {
    format!(
        "Handoff: {goal}\n\n\
         Write the opening message for a new session that continues this work with a fresh context. Its goal: {goal}.\n\n\
         Put in only what the new session needs for that goal: what was decided and why, where the work stands, the files \
         that matter (by path), what was tried and failed, and the next steps. Address it to the new session directly, as I \
         would write it. Leave out everything else from this conversation. Don't run tools or change files now.\n\n\
         Put the message between <handoff> and </handoff>, with nothing after it."
    )
}

/// The goal, when this is a handoff request Titan wrote.
pub fn handoff_goal(text: &str) -> Option<String> {
    if !text.starts_with("Handoff: ") || !text.contains("<handoff> and </handoff>") {
        return None;
    }
    Some(text.lines().next()?.trim_start_matches("Handoff: ").to_string())
}

/// The request as it was typed, for the feed.
pub fn handoff_command(goal: &str) -> String {
    if goal == CARRY_ON_GOAL { "/handoff".into() } else { format!("/handoff {goal}") }
}

pub fn handoff_message(reply: &str) -> Option<String> {
    let mut text = reply;
    if let Some(open) = text.find("<handoff>") {
        text = &text[open + "<handoff>".len()..];
        if let Some(close) = text.find("</handoff>") {
            text = &text[..close];
        }
    }
    let t = text.trim();
    (!t.is_empty()).then(|| t.to_string())
}
