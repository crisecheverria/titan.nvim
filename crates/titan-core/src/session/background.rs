//! What reaches a session without the person having said it: Claude Code's
//! notices, what it runs in the background and how that ended.

use serde_json::Value;

use super::AgentSession;
use crate::board::Live;
use crate::feed::{self, ItemKind};

impl AgentSession {
    /// What still runs, for telling where a subagent stands.
    pub fn live(&self) -> Live<'_> {
        Live { in_turn: self.in_turn() || self.own_turn, background: self.background_tasks.as_deref() }
    }

    /// Whether an agent runs in the background, as Claude Code last said.
    pub fn background_agent(&self) -> bool {
        self.background_agent && self.background_tasks.as_ref().is_some_and(|tasks| !tasks.is_empty())
    }

    pub(super) fn set_background_tasks(&mut self, tasks: &Value) {
        let tasks = tasks.as_array().map(Vec::as_slice).unwrap_or_default();
        // A command left running (a server) isn't one; an unnamed kind may be.
        self.background_agent = tasks.iter().any(|t| t["task_type"].as_str().is_none_or(|kind| kind.contains("agent")));
        self.background_tasks = Some(tasks.iter().map(|t| t["task_id"].as_str().unwrap_or_default().to_string()).collect());
        self.version += 1;
    }

    /// A "user" line: the person's message echoed, tool results, or a
    /// notice of Claude Code's own.
    pub(super) fn handle_user(&mut self, event: &Value) {
        // Claude Code's own, not one Titan sent (a background task
        // finished): it ends the call that started the task. Nothing
        // was owed for it, and folded into a running turn it doesn't
        // end the turn.
        let said = feed::flatten(&event["message"]["content"]);
        if feed::is_task_notice(&said) {
            self.claude_turn_open |= event["isReplay"] == true;
            if feed::end_task(&mut self.items, &said) {
                self.version += 1;
            }
            return;
        }
        // The person's own message, echoed as Claude takes it in:
        // while a turn is open, folded into it.
        if event["isReplay"] == true {
            let folded_in = std::mem::replace(&mut self.claude_turn_open, true);
            self.owed = self.owed.saturating_sub(folded_in as u32);
            return;
        }
        // Notes for the model (a skill's whole SKILL.md), not the conversation.
        if event["isSynthetic"] == true || event["isMeta"] == true {
            return;
        }
        // Otherwise tool results, or a subagent's task; as "assistant", so they aren't the person's turn.
        self.append(&event["message"], "assistant", None, event["parent_tool_use_id"].as_str());
        self.activity = "Thinking".into();
    }

    /// What Claude Code itself has to tell the person, which its own
    /// terminal would show: a permission rule it couldn't save, a plugin
    /// marketplace it couldn't read, a tool it couldn't use in the folder.
    /// Its status lines (level info) aren't news, and one said already in
    /// this conversation isn't said again.
    pub(super) fn say_informational(&mut self, event: &Value) {
        let text = event["content"].as_str().unwrap_or_default().trim();
        if text.is_empty() || event["level"] == "info" {
            return;
        }
        let line = format!("Claude Code: {text}");
        if !self.items.iter().any(|i| matches!(&i.kind, ItemKind::Notice(t) if *t == line)) {
            self.notice(line);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_background_agent_runs_until_its_notice() {
        use crate::board::{Standing, subagents};
        let mut session = AgentSession::new(None, None, crate::ClaudeHome::at(std::env::temp_dir().join("titan-background")));
        let standing = |s: &AgentSession| subagents(&s.items)[0].standing(s.live());
        let tasks = |ids: Value| json!({"type": "system", "subtype": "background_tasks_changed", "tasks": ids});
        assert_eq!(session.background_tasks, None);
        session.owed = 1;
        session.handle(json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "a1", "name": "Agent", "input": {"description": "Look", "prompt": "Look."}}]}}));
        assert_eq!(standing(&session), Standing::Running);
        session.handle(tasks(json!([{"task_id": "t1"}])));
        session.handle(json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "a1", "content": "Async agent launched successfully.\nagentId: t1 (internal)"}]}}));
        session.handle(json!({"type": "result", "subtype": "success"}));
        assert!(!session.in_turn());
        assert_eq!(standing(&session), Standing::Running, "it goes on between turns");
        // Told in the middle of a turn, whose end is still to come.
        session.owed = 1;
        session.claude_turn_open = true;
        let notice = "<task-notification>\n<tool-use-id>a1</tool-use-id>\n<status>completed</status>\n<result>Found it.</result>\n</task-notification>";
        session.handle(json!({"type": "user", "isReplay": true, "message": {"role": "user", "content": notice}}));
        assert!(session.in_turn());
        assert_eq!(standing(&session), Standing::Running, "until it is off the list, which comes next");
        session.handle(tasks(json!([])));
        assert_eq!((standing(&session), subagents(&session.items)[0].status(session.live()).as_str()), (Standing::Done, "Found it."));
        // Told to go on: at work again. Between turns its end is an event of
        // the stream (Claude Code 2.1.358), and names the call that told it.
        session.handle(tasks(json!([{"task_id": "t1", "task_type": "local_agent"}])));
        assert!(standing(&session) == Standing::Running && session.background_agent());
        session.handle(tasks(json!([{"task_id": "b1", "task_type": "local_bash"}])));
        assert!(standing(&session) == Standing::Done && !session.background_agent());
        let told = |call: &str, status: &str| json!({"type": "system", "subtype": "task_notification", "task_id": "t1", "tool_use_id": call, "status": status, "summary": "No luck."});
        let before = session.version;
        session.handle(told("send-message", "failed"));
        assert!(session.version > before);
        assert_eq!((standing(&session), subagents(&session.items)[0].status(session.live()).as_str()), (Standing::Failed, "No luck."));
        let count = session.items.len();
        let mut other = told("gone", "completed");
        other["task_id"] = json!("t9");
        session.handle(other);
        session.handle(json!({"type": "system", "subtype": "task_notification"}));
        assert_eq!(session.items.len(), count);
        // A turn Claude began itself: an agent it waits for there runs.
        session.owed = 0;
        session.handle(json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "a2", "name": "Agent", "input": {"description": "More", "prompt": "Look."}}]}}));
        assert_eq!((session.in_turn(), subagents(&session.items)[1].standing(session.live())), (false, Standing::Running));
        session.handle(json!({"type": "result", "subtype": "success"}));
        assert_eq!(subagents(&session.items)[1].standing(session.live()), Standing::Stopped);
        session.handle_exit(0);
        assert_eq!(session.background_tasks, Some(Vec::new()));
        session.handle(tasks(json!("odd")));
        session.handle(tasks(json!([7, {"id": "x"}])));
        assert_eq!(session.background_tasks, Some(vec![String::new(), String::new()]));
    }
}
