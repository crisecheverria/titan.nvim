//! The Inbox: everything across every session that needs the person, in
//! one list, most pressing first.
//!
//! What it gathers, from each Claude session's feed and from the control
//! plane:
//!  - an agent asking to use a pane it may not (`control::access::Ask`),
//!    which answers itself as a no when its deadline passes;
//!  - a permission request (`can_use_tool`) still pending;
//!  - an AskUserQuestion still unanswered;
//!  - an action auto mode's classifier blocked in the session's latest
//!    turn, not yet allowed;
//!  - a session that failed;
//!  - a session that finished, until the person looks at it or clears it.
//!
//! Within a rank the oldest comes first: what has waited longest is next.
//! Then where the session sits, tab by tab, as ⌘J orders them.
//!
//! This is what needs no window: the items and their order. The app's
//! `workspace/inbox_ui.rs` gathers them from its sessions, draws the sheet
//! and answers through the same calls the cards in the feed use.

use std::time::{Duration, SystemTime};

use crate::feed::{Detail, FeedItem, ItemKind, RequestStatus};

/// One thing waiting on the person.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// An agent wants to type into, read, or run something in a pane.
    Access {
        ask: u64,
        caller: String,
        /// send_text, read_pane, new_split, recipe, or a browser tool.
        action: String,
        /// What would run or be typed.
        text: Option<String>,
        /// "Grant This Pane" applies.
        can_grant: bool,
        /// Until it answers itself as a no.
        left: Duration,
    },
    /// Claude waits for an allow or deny.
    Permission {
        request: String,
        tool: String,
        what: String,
        /// Claude Code's "don't ask again" offer, as its label.
        always: Option<String>,
    },
    /// AskUserQuestion. Only a single question with a single pick is
    /// answered from the Inbox; anything else opens the session.
    Question {
        request: String,
        question: String,
        options: Vec<String>,
        /// It can be answered with one of `options`.
        simple: bool,
    },
    /// Auto mode refused an action in the latest turn.
    Blocked {
        item: u64,
        what: String,
        reason: Option<String>,
        /// The rule allows only this exact action, so "Always" is offered.
        exact: bool,
    },
    /// The session stopped with an error.
    Failed(String),
    /// The session finished a turn: its latest reply, on one line.
    Finished(String),
}

impl Kind {
    /// Lower is more pressing.
    pub fn rank(&self) -> u8 {
        match self {
            // A deadline: it answers itself if left.
            Kind::Access { .. } => 0,
            Kind::Permission { .. } | Kind::Question { .. } => 1,
            Kind::Blocked { .. } => 2,
            Kind::Failed(_) => 3,
            Kind::Finished(_) => 4,
        }
    }

    /// Claude, or an agent, is held up until the person answers.
    pub fn needs_answer(&self) -> bool {
        self.rank() <= 2
    }

    /// One word for scripts and the row's label.
    pub fn word(&self) -> &'static str {
        match self {
            Kind::Access { .. } => "access",
            Kind::Permission { .. } => "permission",
            Kind::Question { .. } => "question",
            Kind::Blocked { .. } => "blocked",
            Kind::Failed(_) => "failed",
            Kind::Finished(_) => "finished",
        }
    }

    /// What the row says it is about.
    pub fn headline(&self) -> String {
        match self {
            Kind::Access { caller, action, text, .. } => match text {
                Some(t) => format!("{caller} wants to {}: {}", verb(action), one_line(t, 120)),
                None => format!("{caller} wants to {}", verb(action)),
            },
            Kind::Permission { tool, what, .. } => format!("{tool}: {}", one_line(what, 140)),
            Kind::Question { question, .. } => one_line(question, 140),
            Kind::Blocked { what, .. } => format!("Blocked: {}", one_line(what, 140)),
            Kind::Failed(why) => format!("Failed: {}", one_line(why, 140)),
            Kind::Finished(reply) if reply.is_empty() => "Finished".into(),
            Kind::Finished(reply) => one_line(reply, 140),
        }
    }
}

fn verb(action: &str) -> &str {
    match action {
        "send_text" => "type into a pane",
        "read_pane" => "read a pane",
        "new_split" => "run a command in a new pane",
        "recipe" => "run a recipe",
        "new_space" => "create a Space",
        a if a.starts_with("browser_") => "use the browser",
        a => a,
    }
}

/// A row of the Inbox: `session` is the app's own key for the session.
#[derive(Clone, Debug, PartialEq)]
pub struct Item<S> {
    pub session: S,
    pub kind: Kind,
    /// Since when it has waited.
    pub since: SystemTime,
}

impl<S: PartialEq> Item<S> {
    /// Whether both are the same thing waiting, whatever its row or its
    /// deadline is now.
    pub fn same(&self, other: &Self) -> bool {
        self.session == other.session
            && match (&self.kind, &other.kind) {
                (Kind::Access { ask: a, .. }, Kind::Access { ask: b, .. }) => a == b,
                (Kind::Permission { request: a, .. }, Kind::Permission { request: b, .. }) => a == b,
                (Kind::Question { request: a, .. }, Kind::Question { request: b, .. }) => a == b,
                (Kind::Blocked { item: a, .. }, Kind::Blocked { item: b, .. }) => a == b,
                (Kind::Failed(_), Kind::Failed(_)) | (Kind::Finished(_), Kind::Finished(_)) => true,
                _ => false,
            }
    }
}

/// The row selected in `rows`, now that they may have changed: `on`'s,
/// wherever it went. One `answered` here gives its place `at` to the next;
/// one gone by itself leaves none selected, so a key meant for it never
/// answers another.
pub fn follow<S: PartialEq>(on: Option<&Item<S>>, answered: bool, at: usize, rows: &[&Item<S>]) -> Option<usize> {
    let last = rows.len().checked_sub(1)?;
    let Some(on) = on else { return Some(at.min(last)) };
    rows.iter().position(|r| r.same(on)).or_else(|| answered.then_some(at.min(last)))
}

/// What a session's feed has waiting on the person: pending requests and
/// questions, and actions blocked since the person last wrote.
pub fn from_feed(items: &[FeedItem]) -> Vec<(Kind, SystemTime)> {
    // Blocked actions before the person's latest message were left behind.
    let turn_start = items.iter().rposition(|i| matches!(i.kind, ItemKind::User(_))).unwrap_or(0);
    let mut found = Vec::new();
    for (index, item) in items.iter().enumerate() {
        match &item.kind {
            ItemKind::PermissionRequest(r) if r.status == RequestStatus::Pending => {
                let kind = match &r.detail {
                    Detail::Questions(questions) => {
                        let first = questions.first();
                        Kind::Question {
                            request: r.id.clone(),
                            question: first.map(|q| q.question.clone()).unwrap_or_else(|| "Claude has a question".into()),
                            options: first.map(|q| q.options.iter().map(|o| o.label.clone()).collect()).unwrap_or_default(),
                            simple: questions.len() == 1 && first.is_some_and(|q| !q.multi_select && !q.options.is_empty()),
                        }
                    }
                    detail => Kind::Permission {
                        request: r.id.clone(),
                        tool: r.tool_name.clone(),
                        what: match detail {
                            Detail::Command(c) => c.clone(),
                            Detail::Write { path, .. } | Detail::Edit { path, .. } => path.clone(),
                            Detail::Other(o) if !o.is_empty() => o.clone(),
                            _ => r.summary.clone().unwrap_or_default(),
                        },
                        always: r.suggestion.as_ref().map(|s| s.label.clone()),
                    },
                };
                found.push((kind, item.at));
            }
            ItemKind::AutoBlocked(a) if !a.allowed && index >= turn_start => {
                found.push((Kind::Blocked { item: item.id, what: a.what.clone(), reason: a.reason.clone(), exact: a.exact_rule }, item.at));
            }
            _ => {}
        }
    }
    found
}

/// The session's latest reply, for a Finished row.
pub fn last_reply(items: &[FeedItem]) -> String {
    items
        .iter()
        .rev()
        .find_map(|i| match &i.kind {
            ItemKind::Assistant(t) if !t.trim().is_empty() => Some(one_line(t, 200)),
            _ => None,
        })
        .unwrap_or_default()
}

/// When the feed last changed, for Failed and Finished rows.
pub fn last_at(items: &[FeedItem]) -> Option<SystemTime> {
    items.last().map(|i| i.at)
}

/// Most pressing first; within a rank the oldest first, then by `place`
/// (where the session sits; `usize::MAX` for nowhere).
pub fn sort<S>(items: &mut [Item<S>], place: impl Fn(&S) -> usize) {
    items.sort_by(|a, b| order(a, b, &place));
}

/// The order [`sort`] puts two items in.
pub fn order<S>(a: &Item<S>, b: &Item<S>, place: impl Fn(&S) -> usize) -> std::cmp::Ordering {
    a.kind.rank().cmp(&b.kind.rank()).then(a.since.cmp(&b.since)).then_with(|| place(&a.session).cmp(&place(&b.session)))
}

/// Whether a row matches what is typed: every word, in its headline or in
/// the session's title, ignoring case.
pub fn matches(kind: &Kind, title: &str, query: &str) -> bool {
    let haystack = format!("{} {} {}", kind.word(), kind.headline(), title).to_lowercase();
    query.split_whitespace().all(|w| haystack.contains(&w.to_lowercase()))
}

/// "12s", "3 min", "2 h", "4 d": how long something has waited.
pub fn waited(since: SystemTime, now: SystemTime) -> String {
    let secs = now.duration_since(since).map(|d| d.as_secs()).unwrap_or(0);
    match secs {
        0..60 => format!("{secs}s"),
        60..3600 => format!("{} min", secs / 60),
        3600..86_400 => format!("{} h", secs / 3600),
        _ => format!("{} d", secs / 86_400),
    }
}

/// Text flattened onto one line, at most `limit` characters.
pub fn one_line(text: &str, limit: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(limit) {
        Some((cut, _)) => format!("{}…", &flat[..cut]),
        None => flat,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feed::{BlockedAction, PermissionRequest, Question, QuestionOption};
    use serde_json::json;

    fn at(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
    }

    fn item(id: u64, kind: ItemKind, secs: u64) -> FeedItem {
        let mut item = FeedItem::new(kind);
        item.id = id;
        item.at = at(secs);
        item
    }

    fn request(id: &str, detail: Detail, status: RequestStatus) -> ItemKind {
        ItemKind::PermissionRequest(PermissionRequest {
            id: id.into(),
            tool_name: "Bash".into(),
            tool: "Bash".into(),
            tool_use_id: None,
            summary: None,
            detail,
            suggestion: None,
            input: json!({}),
            status,
            answers: None,
        })
    }

    #[test]
    fn the_selection_stays_on_its_request() {
        let ask = |id: &str| Item {
            session: 1,
            kind: Kind::Permission { request: id.into(), tool: "Bash".into(), what: id.into(), always: None },
            since: at(1),
        };
        let (one, two, new) = (ask("one"), ask("two"), ask("new"));
        assert_eq!(follow(None, false, 0, &[&one, &two]), Some(0));
        // One came in above.
        assert_eq!(follow(Some(&one), false, 0, &[&new, &one, &two]), Some(1));
        // Answered elsewhere: none, not the next.
        assert_eq!(follow(Some(&one), false, 0, &[&two]), None);
        // Answered here: the next, or the last.
        assert_eq!(follow(Some(&one), true, 0, &[&two]), Some(0));
        assert_eq!(follow(Some(&two), true, 1, &[&one]), Some(0));
        assert_eq!(follow(Some(&one), true, 0, &[]), None);
        // Another session's request of the same id isn't it.
        assert!(!one.same(&Item { session: 2, ..ask("one") }));
    }

    fn blocked(what: &str, allowed: bool) -> ItemKind {
        ItemKind::AutoBlocked(BlockedAction {
            tool_name: "Bash".into(),
            what: what.into(),
            reason: Some("Code from External".into()),
            rule: format!("Bash({what})"),
            exact_rule: true,
            allowed,
        })
    }

    fn question(text: &str, multi: bool, options: &[&str]) -> Question {
        Question {
            question: text.into(),
            header: String::new(),
            multi_select: multi,
            options: options.iter().map(|l| QuestionOption { label: (*l).into(), description: String::new() }).collect(),
        }
    }

    #[test]
    fn only_pending_requests_count() {
        let items = vec![
            item(1, request("a", Detail::Command("ls".into()), RequestStatus::Allowed), 10),
            item(2, request("b", Detail::Command("npm test".into()), RequestStatus::Pending), 20),
            item(3, request("c", Detail::Command("rm".into()), RequestStatus::Denied), 30),
        ];
        let found = from_feed(&items);
        assert_eq!(found.len(), 1);
        assert!(matches!(&found[0].0, Kind::Permission { request, what, .. } if request == "b" && what == "npm test"));
        assert_eq!(found[0].1, at(20));
    }

    #[test]
    fn writes_and_edits_show_their_path() {
        let items = vec![item(1, request("w", Detail::Write { path: "/src/a.rs".into(), content: "x".into() }, RequestStatus::Pending), 1)];
        assert!(matches!(&from_feed(&items)[0].0, Kind::Permission { what, .. } if what == "/src/a.rs"));
    }

    #[test]
    fn a_single_pick_question_is_simple_others_are_not() {
        let one = vec![item(1, request("q", Detail::Questions(vec![question("Which?", false, &["A", "B"])]), RequestStatus::Pending), 1)];
        assert!(matches!(&from_feed(&one)[0].0, Kind::Question { simple: true, options, .. } if options == &["A", "B"]));
        let multi = vec![item(1, request("q", Detail::Questions(vec![question("Which?", true, &["A", "B"])]), RequestStatus::Pending), 1)];
        assert!(matches!(&from_feed(&multi)[0].0, Kind::Question { simple: false, .. }));
        let two = vec![item(1, request("q", Detail::Questions(vec![question("One?", false, &["A"]), question("Two?", false, &["B"])]), RequestStatus::Pending), 1)];
        assert!(matches!(&from_feed(&two)[0].0, Kind::Question { simple: false, question, .. } if question == "One?"));
    }

    #[test]
    fn blocked_actions_count_only_in_the_latest_turn_and_until_allowed() {
        let items = vec![
            item(1, ItemKind::User("first".into()), 1),
            item(2, blocked("curl old", false), 2),
            item(3, ItemKind::User("second".into()), 3),
            item(4, blocked("curl new", false), 4),
            item(5, blocked("curl done", true), 5),
        ];
        let found = from_feed(&items);
        assert_eq!(found.len(), 1);
        assert!(matches!(&found[0].0, Kind::Blocked { item: 4, what, .. } if what == "curl new"));
    }

    #[test]
    fn the_most_pressing_first_then_the_oldest_then_where_they_sit() {
        let access = Kind::Access { ask: 1, caller: "claude".into(), action: "send_text".into(), text: None, can_grant: true, left: Duration::from_secs(30) };
        let permission = |r: &str| Kind::Permission { request: r.into(), tool: "Bash".into(), what: "ls".into(), always: None };
        let mut items = vec![
            Item { session: 1, kind: Kind::Finished("done".into()), since: at(1) },
            Item { session: 2, kind: permission("late"), since: at(50) },
            Item { session: 3, kind: Kind::Failed("exit 1".into()), since: at(2) },
            Item { session: 4, kind: permission("early"), since: at(10) },
            Item { session: 5, kind: access, since: at(99) },
            Item { session: 6, kind: permission("same-time-far"), since: at(10) },
        ];
        // Session 6 sits before session 4.
        sort(&mut items, |s| match s {
            6 => 0,
            4 => 1,
            _ => usize::MAX,
        });
        let order: Vec<i32> = items.iter().map(|i| i.session).collect();
        assert_eq!(order, vec![5, 6, 4, 2, 3, 1]);
    }

    #[test]
    fn filtering_matches_every_word_in_any_field() {
        let kind = Kind::Permission { request: "r".into(), tool: "Bash".into(), what: "npm test".into(), always: None };
        assert!(matches(&kind, "payroll api", "npm payroll"));
        assert!(matches(&kind, "payroll api", "PERMISSION"));
        assert!(!matches(&kind, "payroll api", "npm cargo"));
        assert!(matches(&kind, "anything", ""));
    }

    #[test]
    fn last_reply_skips_empty_and_tools() {
        let items = vec![
            item(1, ItemKind::Assistant("All   tests\npass.".into()), 1),
            item(2, ItemKind::Tool { id: "t".into(), name: "Bash".into(), summary: "ls".into() }, 2),
            item(3, ItemKind::Assistant("  ".into()), 3),
        ];
        assert_eq!(last_reply(&items), "All tests pass.");
    }

    #[test]
    fn headlines_and_waits_read_well() {
        let access = Kind::Access { ask: 1, caller: "claude (api)".into(), action: "send_text".into(), text: Some("npm run dev\n".into()), can_grant: true, left: Duration::ZERO };
        assert_eq!(access.headline(), "claude (api) wants to type into a pane: npm run dev");
        assert_eq!(waited(at(0), at(42)), "42s");
        assert_eq!(waited(at(0), at(3 * 60 + 5)), "3 min");
        assert_eq!(waited(at(0), at(2 * 3600)), "2 h");
        assert_eq!(one_line("abcdef", 3), "abc…");
    }
}
