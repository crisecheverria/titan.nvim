//! Spaces in titand: a name, a goal, a project, and a session that does the
//! work in a worktree of its own, on the branch `space/<name>`. Opening a
//! Space again carries its last conversation on. Its board says where the
//! work stands, from git: what's committed on the branch, what isn't yet,
//! and the change since it started.
//!
//! Kept in `titand/spaces.json`. Fields this file doesn't know are kept as
//! they were, so a Space another program wrote keeps what it said.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::Sender;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use titan_core::ClaudeHome;
use titan_core::worktree::Worktree;

use crate::host::{Host, Kind, Start};

/// One Space.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Space {
    pub id: String,
    pub name: String,
    pub goal: String,
    /// The project folder it was made from.
    pub project: String,
    #[serde(default = "SystemTime::now")]
    pub created: SystemTime,
    /// Its checkout: a worktree of the project on `space/<name>`.
    #[serde(default)]
    pub worktree: Option<Worktree>,
    /// Its session's key, while it runs, and its conversation.
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub conversation: Option<String>,
    /// The session's summary (worker_ledger).
    #[serde(default)]
    pub ledger: Option<String>,
    /// What this file doesn't know, kept as it was.
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// titand's Spaces.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Store {
    pub spaces: Vec<Space>,
    /// The person's name.
    #[serde(default)]
    pub owner: String,
}

impl Store {
    pub fn space(&self, id: &str) -> Option<&Space> {
        self.spaces.iter().find(|s| s.id == id)
    }

    pub fn space_mut(&mut self, id: &str) -> Option<&mut Space> {
        self.spaces.iter_mut().find(|s| s.id == id)
    }

    /// The Space a session is the agent of.
    pub fn of_agent(&self, key: &str) -> Option<&Space> {
        self.spaces.iter().find(|s| s.agent.as_deref() == Some(key))
    }

    /// Whether a new Space may be called `name`: why not, when it may not.
    pub fn name_free(&self, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 80 {
            return Err("A Space needs a name, at most 80 characters.".into());
        }
        if self.spaces.iter().any(|s| s.name.eq_ignore_ascii_case(name)) {
            return Err(format!("There is a Space called {name} already."));
        }
        Ok(())
    }

    pub fn create(&mut self, name: &str, goal: &str, project: &str) -> Result<&mut Space, String> {
        self.name_free(name)?;
        self.spaces.push(Space {
            id: titan_core::control::new_key(),
            name: name.trim().into(),
            goal: goal.trim().chars().take(500).collect(),
            project: project.into(),
            created: SystemTime::now(),
            worktree: None,
            agent: None,
            conversation: None,
            ledger: None,
            rest: Map::new(),
        });
        Ok(self.spaces.last_mut().expect("just pushed"))
    }
}

/// The Space's branch for a Space called `name`.
pub fn branch_for(name: &str) -> String {
    let words: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { ' ' }).collect();
    let slug = words.split_whitespace().collect::<Vec<_>>().join("-");
    format!("space/{}", if slug.is_empty() { "space".to_string() } else { slug.chars().take(40).collect() })
}

/// What a Space's session is told, for the whole session.
pub const PROMPT: &str = "You are this Space's agent, working in its own checkout: a worktree of the project on the Space's branch. \
Commit to that branch as you go, in small steps with clear messages; don't push, merge or open pull requests unless the user asks. \
Keep replies short and plain: say what changed and what you need from the user, not each step you took.";

/// The first message of a Space's session.
pub fn brief(name: &str, goal: &str, project: &str, branch: &str) -> String {
    let goal = if goal.trim().is_empty() { "It has no goal written down yet: ask what the work is for.".to_string() } else { format!("Its goal: {}", goal.trim()) };
    format!(
        "[Titan Space] This session is the agent of the Space \"{name}\", for the project {project}, in a worktree of its own on the branch {branch}. {goal}\n\
Your job is the work itself, directed toward the goal.\n\
Now greet in one sentence: the Space's name and its goal."
    )
}

pub fn default_file() -> PathBuf {
    titan_core::paths::support_dir().join("titand").join("spaces.json")
}

/// titand's Spaces; none yet when it has no file.
pub fn load(file: &Path) -> Store {
    let mut store = std::fs::read(file).ok().and_then(|d| serde_json::from_slice::<Store>(&d).ok()).unwrap_or_default();
    if store.owner.is_empty() {
        store.owner = std::env::var("USER").unwrap_or_else(|_| "You".into());
    }
    store
}

pub fn save(store: &Store, file: &Path) -> std::io::Result<()> {
    titan_core::state::SavedState::write(&serde_json::to_vec_pretty(store).unwrap_or_default(), file)
}

fn checkout(space: &Space) -> Option<&Worktree> {
    space.worktree.as_ref().filter(|w| w.exists())
}

/// `git` in `dir`: what it printed, or why it couldn't.
fn git(dir: &Path, args: &[&str]) -> String {
    match Command::new("git").args(args).current_dir(dir).env("NO_COLOR", "1").output() {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout).trim_end().to_string(),
        Ok(out) => String::from_utf8_lossy(&out.stderr).trim().to_string(),
        Err(e) => format!("git couldn't run: {e}"),
    }
}

/// The most commits the board lists.
const MOST_COMMITS: usize = 20;

/// The branch `tree` is on now (the session may have moved it), else the
/// one it was made on.
pub fn branch_now(tree: &Worktree) -> String {
    let now = git(Path::new(&tree.path), &["branch", "--show-current"]);
    if now.is_empty() || now.contains(' ') { tree.branch.clone() } else { now }
}

/// Where the work stands in `tree`, from git: titled parts. Only the
/// branch's own commits: one merged in from elsewhere is one line, not
/// all it brought.
pub fn git_board(tree: &Worktree) -> Vec<(String, String)> {
    let dir = Path::new(&tree.path);
    let range = format!("{}..HEAD", tree.base);
    let or = |text: String, none: &str| if text.is_empty() { none.to_string() } else { text };
    let most = format!("-{}", MOST_COMMITS);
    let mut commits = git(dir, &["log", "--oneline", "--no-decorate", "--first-parent", &most, &range]);
    let count: usize = git(dir, &["rev-list", "--count", "--first-parent", &range]).parse().unwrap_or(0);
    if count > MOST_COMMITS {
        commits.push_str(&format!("\n… and {} more", count - MOST_COMMITS));
    }
    vec![
        ("Committed on ".to_string() + &branch_now(tree), or(commits, "Nothing yet.")),
        ("Not committed yet".into(), or(git(dir, &["status", "--short"]), "Nothing: the checkout is clean.")),
        ("Changed since it started".into(), or(git(dir, &["diff", "--stat", &tree.base]), "Nothing.")),
    ]
}


impl Host {

    pub(crate) fn save_spaces(&self) {
        if let Err(e) = save(&self.spaces, &self.opts.spaces_file) {
            eprintln!("titand: couldn't save {}: {e}", self.opts.spaces_file.display());
        }
    }

    pub fn spaces_list(&self) -> Value {
        let spaces: Vec<Value> = self
            .spaces
            .spaces
            .iter()
            .map(|s| {
                let running = s.agent.as_deref().and_then(|k| self.sessions.iter().find(|h| h.key == k));
                json!({
                    "id": s.id,
                    "name": s.name,
                    "goal": s.goal,
                    "project": s.project,
                    "branch": s.worktree.as_ref().map(|w| w.branch.clone()),
                    "checkout": s.worktree.as_ref().map(|w| w.path.clone()),
                    "gone": checkout(s).is_none(),
                    "agent": running.map(|h| h.key.clone()),
                    "state": running.map(|h| crate::wire::state(&h.session.state).0),
                    "needs_you": running.is_some_and(|h| crate::wire::needs_you(&h.session)),
                })
            })
            .collect();
        json!({ "type": "spaces", "spaces": spaces })
    }

    /// A new Space: its worktree of `project` on `space/<name>`, and its
    /// session, briefed, in it.
    pub fn new_space(&mut self, name: &str, goal: &str, project: &str) -> Result<(String, String), String> {
        let project = std::fs::canonicalize(project).map_err(|_| format!("There is no folder {project}."))?.to_string_lossy().into_owned();
        self.spaces.name_free(name)?;
        let branch = branch_for(name);
        let tree = Worktree::create(&project, &branch, "HEAD").map_err(|e| format!("Couldn't make the Space's worktree: {e}"))?;
        // Trusting the project covers its worktree.
        let home = titan_core::accounts::Accounts::load().for_folder(Path::new(&project)).map(|a| a.home()).unwrap_or_else(ClaudeHome::current);
        if home.is_trusted(Path::new(&tree.repository)) && !home.is_trusted(Path::new(&tree.path)) {
            let _ = home.trust(Path::new(&tree.path));
        }
        let space = self.spaces.create(name, goal, &project)?;
        space.worktree = Some(tree);
        let id = space.id.clone();
        self.save_spaces();
        let key = self.start_space_agent(&id, None)?;
        Ok((id, key))
    }

    /// Its session: the one running, else a new one, carrying its last
    /// conversation on when Claude still has it.
    pub fn open_space(&mut self, id: &str) -> Result<String, String> {
        let space = self.spaces.space(id).ok_or("There is no such Space.")?;
        if let Some(key) = space.agent.clone().filter(|k| self.sessions.iter().any(|h| &h.key == k)) {
            return Ok(key);
        }
        let resume = space.conversation.clone();
        self.start_space_agent(id, resume)
    }

    fn start_space_agent(&mut self, id: &str, resume: Option<String>) -> Result<String, String> {
        let space = self.spaces.space(id).ok_or("There is no such Space.")?.clone();
        let tree = checkout(&space).ok_or_else(|| {
            let at = space.worktree.as_ref().map(|w| w.path.clone()).unwrap_or_else(|| "its worktree".into());
            format!("{at} is gone, so this Space's session can't start there.")
        })?;
        let home = titan_core::accounts::Accounts::load().for_folder(Path::new(&tree.path)).map(|a| a.home()).unwrap_or_else(ClaudeHome::current);
        let resume = resume.filter(|c| titan_core::transcript::find(c, Path::new(&tree.path), &home).is_some());
        let brief = resume.is_none().then(|| brief(&space.name, &space.goal, &space.project, &tree.branch));
        let key = self.start_session(Start {
            cwd: PathBuf::from(&tree.path),
            home,
            title: Some(format!("Space: {}", space.name)),
            text: brief,
            parent: None,
            model: None,
            effort: None,
            resume,
            kind: Kind::SpaceAgent,
        });
        if let Some(s) = self.spaces.space_mut(id) {
            s.agent = Some(key.clone());
        }
        self.save_spaces();
        Ok(key)
    }

    /// Space `id` no longer listed. Its session stays open, no longer a
    /// Space's. With `worktree`, its checkout goes too, with what wasn't
    /// committed there, and its session first, since it works in it; its
    /// branch keeps every commit.
    pub fn delete_space(&mut self, id: &str, worktree: bool) -> Result<(), String> {
        let space = self.spaces.space(id).ok_or("There is no such Space.")?.clone();
        if worktree && let Some(tree) = space.worktree.as_ref().filter(|t| t.exists()) {
            if let Some(agent) = &space.agent {
                self.end_session(agent);
            }
            tree.remove(true).map_err(|e| format!("The worktree is still there: {e}"))?;
        }
        self.spaces.spaces.retain(|s| s.id != id);
        self.save_spaces();
        Ok(())
    }

    /// The conversation a Space's session is on, kept for when it is
    /// opened again.
    pub(crate) fn note_space_conversations(&mut self) {
        let mut changed = false;
        for h in &self.sessions {
            let Some(conversation) = h.session.conversation_id().map(String::from) else {
                continue;
            };
            if let Some(space) = self.spaces.spaces.iter_mut().find(|s| s.agent.as_deref() == Some(h.key.as_str()))
                && space.conversation.as_deref() != Some(&conversation)
            {
                space.conversation = Some(conversation);
                changed = true;
            }
        }
        if changed {
            self.save_spaces();
        }
    }

    /// Where the work stands: its goal, then git's parts. Run off the main
    /// loop, answered on `reply`.
    pub fn space_board(&self, id: &str, reply: Sender<Value>) {
        let Some(space) = self.spaces.space(id) else {
            let _ = reply.send(json!({ "type": "error", "error": "There is no such Space." }));
            return;
        };
        let Some(tree) = checkout(space).cloned() else {
            let _ = reply.send(json!({ "type": "error", "error": "The Space's worktree is gone." }));
            return;
        };
        let (name, id, goal) = (space.name.clone(), space.id.clone(), space.goal.clone());
        std::thread::spawn(move || {
            let mut parts = vec![("Goal".to_string(), goal)];
            parts.extend(git_board(&tree));
            let branch = branch_now(&tree);
            let sections: Vec<Value> = parts.into_iter().map(|(title, text)| json!({ "title": title, "text": text })).collect();
            let _ = reply.send(json!({ "type": "board", "space": id, "name": name, "checkout": tree.path, "branch": branch, "sections": sections }));
        });
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branch_names() {
        assert_eq!(branch_for("Fix the Login!"), "space/fix-the-login");
        assert_eq!(branch_for("¿?"), "space/space");
    }

    #[test]
    fn names_are_unique_and_short() {
        let mut store = Store::default();
        store.create("Docs", "", "/tmp").unwrap();
        assert!(store.create("docs", "", "/tmp").is_err());
        assert!(store.name_free("").is_err());
        assert!(store.name_free(&"x".repeat(81)).is_err());
    }

    #[test]
    fn keeps_what_it_doesnt_know() {
        let text = r#"{"spaces":[{"id":"a","name":"N","goal":"G","project":"/p","created":{"secs_since_epoch":1,"nanos_since_epoch":0},"worktree":null,"agent":null,"conversation":"c","hosts":["x"],"threads":[]}],"owner":"me"}"#;
        let store: Store = serde_json::from_str(text).unwrap();
        assert_eq!(store.spaces[0].conversation.as_deref(), Some("c"));
        let again = serde_json::to_value(&store).unwrap();
        assert_eq!(again["spaces"][0]["hosts"], json!(["x"]));
        assert_eq!(again["spaces"][0]["threads"], json!([]));
    }

    #[test]
    fn the_brief_names_the_space_goal_and_branch() {
        let b = brief("Docs", "Write the guide", "/p", "space/docs");
        assert!(b.contains("\"Docs\"") && b.contains("Its goal: Write the guide") && b.contains("space/docs"));
        assert!(brief("Docs", " ", "/p", "space/docs").contains("no goal written down"));
    }
}
