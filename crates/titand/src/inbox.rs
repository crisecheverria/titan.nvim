//! The Inbox: everything across titand's sessions that needs the person, in
//! one list, most pressing first. What goes in it and in what order is
//! titan-core's (`titan_core::inbox`), as in Titan GPUI's Inbox: a pane a
//! session asks to use, a permission or question still open, an action auto
//! mode blocked, a session that failed, and one that finished, until it is
//! looked at. Answered with the ops a feed uses.

use std::time::{Instant, SystemTime};

use serde_json::{Value, json};
use titan_core::AgentState;
use titan_core::control::access::ASK_TIMEOUT;
use titan_core::feed::{Detail, ItemKind};
use titan_core::inbox::{self, Item, Kind};

use crate::host::Host;
use crate::panes::Waiting;

impl Host {
    /// The questions of an AskUserQuestion still open in a session.
    fn questions_of(&self, session: &str, request: &str) -> Value {
        let items = self.sessions.iter().find(|h| h.key == session).map(|h| h.session.items.as_slice()).unwrap_or_default();
        items
            .iter()
            .find_map(|i| match &i.kind {
                ItemKind::PermissionRequest(r) if r.id == request => match &r.detail {
                    Detail::Questions(q) => Some(crate::wire::questions(q)),
                    _ => None,
                },
                _ => None,
            })
            .unwrap_or_else(|| json!([]))
    }

    pub fn inbox(&self) -> Value {
        let (now, instant) = (SystemTime::now(), Instant::now());
        let title_of = |key: &str| {
            self.sessions.iter().find(|h| h.key == key).map(|h| h.session.title.clone().unwrap_or_else(|| h.session.display_name())).unwrap_or_else(|| key.to_string())
        };
        let mut rows: Vec<(Item<String>, String)> = Vec::new();
        for (id, ask) in &self.asks {
            let left = ask.until.saturating_duration_since(instant);
            let (action, text) = match &ask.waiting {
                Waiting::Split { request, .. } => ("new_split", request.arguments.get("command").cloned()),
                Waiting::Send { text, .. } => ("send_text", Some(text.clone())),
            };
            let kind = Kind::Access { ask: *id, caller: title_of(&ask.session), action: action.into(), text, can_grant: true, left };
            rows.push((Item { session: ask.session.clone(), kind, since: now - ASK_TIMEOUT.saturating_sub(left) }, title_of(&ask.session)));
        }
        for h in &self.sessions {
            let s = &h.session;
            let title = title_of(&h.key);
            for (kind, since) in inbox::from_feed(&s.items) {
                rows.push((Item { session: h.key.clone(), kind, since }, title.clone()));
            }
            let since = inbox::last_at(&s.items).unwrap_or(now);
            match &s.state {
                AgentState::Error(why) => rows.push((Item { session: h.key.clone(), kind: Kind::Failed(why.clone()), since }, title)),
                // A worker's ending is its parent's to read, in its report.
                _ if h.unseen && h.parent.is_none() && !s.in_turn() => {
                    rows.push((Item { session: h.key.clone(), kind: Kind::Finished(inbox::last_reply(&s.items)), since }, title))
                }
                _ => {}
            }
        }
        let place = |key: &String| self.sessions.iter().position(|h| &h.key == key).unwrap_or(usize::MAX);
        rows.sort_by(|a, b| inbox::order(&a.0, &b.0, place));
        let items: Vec<Value> = rows
            .into_iter()
            .map(|(item, title)| {
                let mut v = json!({
                    "session": item.session,
                    "title": title,
                    "word": item.kind.word(),
                    "headline": item.kind.headline(),
                    "needs_answer": item.kind.needs_answer(),
                    "waited": inbox::waited(item.since, now),
                });
                match &item.kind {
                    Kind::Access { ask, .. } => v["ask"] = json!(ask),
                    Kind::Permission { request, always, .. } => {
                        v["request_id"] = json!(request);
                        v["always"] = json!(always);
                    }
                    Kind::Question { request, question, options, simple } => {
                        v["request_id"] = json!(request);
                        v["question"] = json!(question);
                        v["options"] = json!(if *simple { options.clone() } else { Vec::new() });
                        // All of it, for a viewer that asks each in turn.
                        v["questions"] = self.questions_of(&item.session, request);
                    }
                    Kind::Blocked { item, exact, .. } => {
                        v["item"] = json!(item);
                        v["exact"] = json!(exact);
                    }
                    Kind::Failed(_) | Kind::Finished(_) => {}
                }
                v
            })
            .collect();
        json!({ "type": "inbox", "items": items })
    }
}
