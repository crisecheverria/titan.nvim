//! What survives a restart (Swift's `SavedState`): the tabs and their
//! splits, and what each pane showed. Shells come back as new shells in
//! their last folder; Claude panes as the same conversation, resumed, with
//! Claude started only when next used; browsers at their page.
//!
//! A Claude pane also keeps what Titan knows of it and Claude doesn't: its
//! pane key (`TITAN_PANE`, so its workers' reports still find it), whether
//! it is a worker and whose, a report it still owes, its recurring checks,
//! its summary, and the Space it is the agent of.
//!
//! The file is the GPUI app's own (`state.json` in its support folder),
//! never Swift Titan's. Ids are the panes' and sessions' ids at save time;
//! the restorer maps them onto new ones.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::session::{Effort, PermissionMode};
use crate::sandbox::Sandbox;
use crate::workers::{OwedReport, Schedule};

pub const VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedState {
    pub version: u32,
    pub tabs: Vec<SavedTab>,
    /// The tab in front, by index.
    #[serde(rename = "currentTab")]
    pub current_tab: usize,
    pub sessions: Vec<SavedSession>,
    /// The sidebar's width and folded projects (Swift keeps these in its
    /// defaults); absent in a file from before the sidebar.
    #[serde(default, skip_serializing_if = "SavedSidebar::is_default")]
    pub sidebar: SavedSidebar,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedSidebar {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    /// Projects folded up, by their roots.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collapsed: Vec<String>,
}

impl SavedSidebar {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedTab {
    pub root: SavedPane,
    /// The focused pane's saved id.
    pub focused: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SavedPane {
    Leaf {
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<u64>,
    },
    Split {
        horizontal: bool,
        fraction: f32,
        first: Box<SavedPane>,
        second: Box<SavedPane>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
#[allow(clippy::large_enum_variant, reason = "read and written once per launch")]
pub enum SavedSession {
    Shell {
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        /// What a program in it asked to be started again as (OSC 7577).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resume: Option<crate::resume::Command>,
    },
    Agent(SavedAgent),
    Browser {
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        /// The key of the conversation driving it, if one is.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        owner: Option<String>,
    },
    /// A Markdown file in Titan's viewer.
    Viewer { id: u64, path: String },
    /// Workflows and Agents.
    Workflows { id: u64 },
}

impl SavedSession {
    pub fn id(&self) -> u64 {
        match self {
            Self::Shell { id, .. } | Self::Browser { id, .. } | Self::Viewer { id, .. } | Self::Workflows { id } => *id,
            Self::Agent(agent) => agent.id,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedAgent {
    pub id: u64,
    /// Its pane key, kept so what refers to it (a worker's parent, a Space)
    /// finds it again.
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Claude's conversation id, if it got as far as having one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<String>,
    /// The Claude folder its transcript lives under.
    #[serde(rename = "homeRoot")]
    pub home_root: String,
    #[serde(rename = "configDirOverride", default, skip_serializing_if = "Option::is_none")]
    pub config_dir_override: Option<String>,
    /// Claude Code's flag for it (`auto`, `bypassPermissions`…).
    #[serde(rename = "permissionMode")]
    pub permission_mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// Its tab's name: a worker's, a Space's, or its first message's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<SavedRole>,
    /// A report it still owes the session that started it.
    #[serde(rename = "owedReport", default, skip_serializing_if = "Option::is_none")]
    pub owed_report: Option<OwedReport>,
    /// Its recurring checks (worker_schedule).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub schedules: Vec<Schedule>,
    /// The summary it keeps (worker_ledger).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ledger: Option<String>,    /// Its Claude process in titan-agentd, to reattach to when it is
    /// still running there (`agentd::Id`, as text).
    /// The tools its process started with (`launch::tools_fingerprint`).
    #[serde(rename = "launchedWith", default, skip_serializing_if = "Option::is_none")]
    pub launched_with: Option<String>,
    #[serde(rename = "daemonID", default, skip_serializing_if = "Option::is_none")]
    pub daemon_id: Option<String>,
    /// The daemon it runs in, when it isn't Titan's own (a session Benji
    /// handed over, in Benji's daemon).
    #[serde(rename = "daemonAt", default, skip_serializing_if = "Option::is_none")]
    pub daemon_at: Option<std::path::PathBuf>,
    /// The worktree Titan made for it (⌘⇧N, or a worker's), released when
    /// the session closes, after a restart too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<crate::worktree::Worktree>,
    /// Started lean (`profile.rs`); none is full, as every pane was before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<crate::PaneProfile>,
    /// What outside content its conversation has read (`taint.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tainted: Option<String>,
    /// Another agent than Claude (`acp.rs`), by its key: `antigravity`.
    #[serde(rename = "acpAgent", default, skip_serializing_if = "Option::is_none")]
    pub acp_agent: Option<String>,
}

impl SavedAgent {
    pub fn mode(&self) -> Option<PermissionMode> {
        PermissionMode::ALL.into_iter().find(|m| m.flag() == self.permission_mode)
    }

    pub fn effort(&self) -> Option<Effort> {
        self.effort.as_deref().and_then(Effort::parse)
    }
}

/// What Titan made a Claude pane for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SavedRole {
    /// A worker of the session with pane key `parent`.
    Worker {
        parent: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sandbox: Option<Sandbox>,
    },
    /// The agent of a solo Space.
    SpaceAgent { space: String, sandbox: Sandbox },
}

impl SavedState {
    /// `state.json` in the GPUI app's support folder.
    pub fn file() -> PathBuf {
        crate::paths::support_dir().join("state.json")
    }

    /// None when nothing is saved or it can't be read: a bad file costs the
    /// layout, not the launch.
    pub fn load_from(file: &std::path::Path) -> Option<Self> {
        let data = std::fs::read(file).ok()?;
        let state: Self = serde_json::from_slice(&data).ok()?;
        (state.version == VERSION).then_some(state)
    }

    pub fn encode(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).unwrap_or_default()
    }

    /// Written whole beside the file, then moved over it. Only this user
    /// may read it: resume commands can hold secrets.
    pub fn write(data: &[u8], file: &std::path::Path) -> std::io::Result<()> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let staging = file.with_extension("json.new");
        let _ = std::fs::remove_file(&staging);
        std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&staging)?.write_all(data)?;
        std::fs::rename(staging, file)
    }

    /// Every agent, by saved id.
    pub fn agents(&self) -> impl Iterator<Item = &SavedAgent> {
        self.sessions.iter().filter_map(|s| match s {
            SavedSession::Agent(a) => Some(a),
            _ => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::*;
    use crate::workers::ReportWatch;

    #[test]
    fn round_trip() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(2_000_000_000);
        let worker = SavedAgent {
            id: 7,
            key: "w1".into(),
            cwd: Some("/tmp/p".into()),
            conversation: Some("c-1".into()),
            home_root: "/Users/me/.claude".into(),
            permission_mode: PermissionMode::AcceptEdits.flag().into(),
            effort: Some("high".into()),
            title: Some("Fix login".into()),
            role: Some(SavedRole::Worker { parent: "p1".into(), sandbox: None }),
            owed_report: Some(OwedReport::new("p1", &ReportWatch::new("do it", true, None, false))),
            worktree: Some(crate::worktree::Worktree {
                path: "/tmp/p.worktrees/worker-fix".into(),
                branch: "worker/fix".into(),
                repository: "/tmp/p".into(),
                base: "abc123".into(),
                made_branch: true,
                linked: Vec::new(),
            }),
            ..Default::default()
        };
        let parent = SavedAgent {
            id: 8,
            key: "p1".into(),
            home_root: "/Users/me/.claude".into(),
            permission_mode: "auto".into(),
            schedules: vec![Schedule::new("check CI", 30, now, "ab12".into())],
            ledger: Some("1 working".into()),
            ..Default::default()
        };
        let state = SavedState {
            version: VERSION,
            tabs: vec![SavedTab {
                root: SavedPane::Split {
                    horizontal: true,
                    fraction: 0.4,
                    first: Box::new(SavedPane::Leaf { id: 1, session: Some(3) }),
                    second: Box::new(SavedPane::Leaf { id: 2, session: Some(8) }),
                },
                focused: 2,
                name: None,
            }],
            current_tab: 0,
            sessions: vec![
                SavedSession::Shell { id: 3, cwd: Some("/tmp".into()), resume: None },
                SavedSession::Agent(parent),
                SavedSession::Agent(worker),
                SavedSession::Browser { id: 9, url: Some("https://example.com/".into()), owner: Some("p1".into()) },
            ],
            sidebar: SavedSidebar { width: Some(310.), collapsed: vec!["/p/api".into()] },
        };
        let dir = std::env::temp_dir().join(format!("titan-state-{}", std::process::id()));
        let file = dir.join("state.json");
        SavedState::write(&state.encode(), &file).unwrap();
        let back = SavedState::load_from(&file).unwrap();
        assert_eq!(back, state);
        let worker = back.agents().find(|a| a.key == "w1").unwrap();
        assert_eq!(worker.mode(), Some(PermissionMode::AcceptEdits));
        assert_eq!(worker.effort(), Some(Effort::High));
        assert_eq!(back.agents().find(|a| a.key == "p1").unwrap().schedules[0].every, 30);
        // Another version, or a broken file, is nothing.
        std::fs::write(&file, br#"{"version": 2, "tabs": [], "currentTab": 0, "sessions": []}"#).unwrap();
        assert!(SavedState::load_from(&file).is_none());
        std::fs::write(&file, b"{").unwrap();
        assert!(SavedState::load_from(&file).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
