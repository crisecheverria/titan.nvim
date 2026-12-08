//! reminder_lists, reminder_list, reminder_add and reminder_done: Benji's
//! sessions keep the person's todos and reminders in Apple Reminders, which
//! shows them on their phone too and notifies them when one is due, with
//! Benji running or not.
//! The helper hands the calls to the assistant (`control::assistant_socket`),
//! which asks macOS: the permission to use Reminders is given to the app.

use serde_json::{Value, json};

pub const LISTS: &str = "reminder_lists";
pub const LIST: &str = "reminder_list";
pub const ADD: &str = "reminder_add";
pub const DONE: &str = "reminder_done";
pub const TOOLS: [&str; 4] = [LISTS, LIST, ADD, DONE];

/// Those that only look: allowed without asking.
pub const READ_ONLY: &[&str] = &[LISTS, LIST];

/// Whether the assistant answers it.
pub fn is_tool(name: &str) -> bool {
    TOOLS.contains(&name)
}

/// The reminder_* tools, in the order they're listed.
pub fn tools() -> Vec<Value> {
    vec![
        json!({"name": LISTS,
            "description": "The user's lists in Apple Reminders, each with how many reminders are open in it, and which \
one new reminders go to.",
            "inputSchema": {"type": "object", "properties": {}}}),
        json!({"name": LIST,
            "description": "The open reminders in one of the user's lists in Apple Reminders, or in all of them: each \
with when it is due, its notes and its id, which reminder_done takes. Use it when the user asks what they have to do.",
            "inputSchema": {"type": "object", "properties": {
                "list": {"type": "string", "description": "The list's name; every list unless given."},
            }}}),
        json!({"name": ADD,
            "description": "Add a reminder to Apple Reminders, where the user sees it on their Mac and phone. With a due \
date and time, macOS notifies them then, with Benji running or not. Use it for \"remind me to…\" and for a todo they want \
kept there.",
            "inputSchema": {"type": "object", "properties": {
                "title": {"type": "string", "description": "What to do, as the user would write it."},
                "list": {"type": "string", "description": "The list's name; the one new reminders go to unless given."},
                "due": {"type": "string", "description": "When, in the user's own time: a date (2026-12-06) or a date and a time (2026-12-06 17:00). Work it out from today's date."},
                "notes": {"type": "string", "description": "More about it."},
            }, "required": ["title"]}}),
        json!({"name": DONE,
            "description": "Tick a reminder off as done in Apple Reminders.",
            "inputSchema": {"type": "object", "properties": {
                "id": {"type": "string", "description": "The reminder's id, as reminder_list gives it."},
            }, "required": ["id"]}}),
    ]
}

pub const PROMPT: &str = "The mcp__titan__reminder_* tools (load them with ToolSearch) keep the user's todos and reminders in \
Apple Reminders, which shows them on their phone and notifies them: reminder_add for \"remind me to…\" or a todo they want \
there (with due, a date or a date and a time worked out from today's date, they are notified then), reminder_list for what is \
open, reminder_done to tick one off by the id reminder_list gives, reminder_lists for their lists. macOS asks the user once \
whether Benji may use Reminders. Todos they keep in a file stay in that file.";

/// When a reminder is due: a day, or a time on one, in the person's own time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Due {
    pub year: i64,
    pub month: i64,
    pub day: i64,
    /// The hour and the minute.
    pub time: Option<(i64, i64)>,
}

fn days_in(year: i64, month: i64) -> i64 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => 31,
    }
}

impl Due {
    /// "2026-12-06", "2026-12-06 17:00" or "2026-12-06T17:00" (seconds,
    /// when given, are dropped).
    pub fn parse(text: &str) -> Result<Due, String> {
        let wrong = || format!("due is a date, as 2026-12-06, or a date and a time, as 2026-12-06 17:00, not \"{text}\".");
        let numbers = |part: &str, by: char| part.split(by).map(|n| n.parse::<i64>().ok().filter(|_| n.len() <= 4)).collect::<Option<Vec<i64>>>();
        let said = text.trim();
        let (date, time) = match said.split_once(['T', ' ']) {
            Some((date, time)) => (date, Some(time.trim())),
            None => (said, None),
        };
        let [year, month, day] = numbers(date, '-').and_then(|n| <[i64; 3]>::try_from(n).ok()).ok_or_else(wrong)?;
        if !(1..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=days_in(year, month)).contains(&day) {
            return Err(wrong());
        }
        let time = match time {
            None => None,
            Some(time) => match numbers(time, ':').ok_or_else(wrong)?[..] {
                [hour, minute] | [hour, minute, _] if (0..24).contains(&hour) && (0..60).contains(&minute) => Some((hour, minute)),
                _ => return Err(wrong()),
            },
        };
        Ok(Due { year, month, day, time })
    }

    /// As it is written: "2026-12-06 17:00".
    pub fn said(&self) -> String {
        let day = format!("{:04}-{:02}-{:02}", self.year, self.month, self.day);
        match self.time {
            Some((hour, minute)) => format!("{day} {hour:02}:{minute:02}"),
            None => day,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_or_a_time_on_one() {
        assert_eq!(Due::parse("2026-12-06"), Ok(Due { year: 2026, month: 12, day: 6, time: None }));
        let at_five = Due { year: 2026, month: 12, day: 6, time: Some((17, 0)) };
        assert_eq!(Due::parse("2026-12-06 17:00"), Ok(at_five));
        assert_eq!(Due::parse(" 2026-12-06T17:00:30 "), Ok(at_five));
        assert_eq!(Due::parse("2028-02-29").map(|d| d.said()).as_deref(), Ok("2028-02-29"));
        assert_eq!(at_five.said(), "2026-12-06 17:00");
        assert_eq!(Due::parse("2026-1-5 9:05").map(|d| d.said()).as_deref(), Ok("2026-01-05 09:05"));
    }

    #[test]
    fn what_isnt_a_date_is_said() {
        for wrong in ["tomorrow", "2026-13-01", "2026-02-30", "2027-02-29", "2026-12-06 25:00", "2026-12-06 17", "06/12/2026", "", "2026-12-06 17:60", "2026-12--6"] {
            let why = Due::parse(wrong).unwrap_err();
            assert!(why.starts_with("due is a date") && why.contains(wrong), "{why}");
        }
    }

    #[test]
    fn the_tools_are_the_four() {
        let names: Vec<String> = tools().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
        assert_eq!(names, TOOLS);
        assert!(READ_ONLY.iter().all(|t| is_tool(t)) && !READ_ONLY.contains(&ADD) && !READ_ONLY.contains(&DONE));
        assert!(!is_tool("terminal_run"));
    }
}
