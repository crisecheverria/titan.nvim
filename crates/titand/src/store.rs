//! What titand keeps across restarts: its sessions, each as Titan saves a
//! Claude pane (`SavedAgent`), in `titand/state.json` in Titan's support
//! folder. On its first start it takes in Titan GPUI's sessions
//! (`state.json`) as conversations to resume, without their processes in
//! titan-agentd, so the two never answer for one session.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use titan_core::state::{SavedAgent, SavedRole, SavedState};

pub const VERSION: u32 = 1;

#[derive(Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Stored {
    pub version: u32,
    pub sessions: Vec<Stored1>,
}

/// One session: Titan's record of it, and when it last had news.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Stored1 {
    #[serde(flatten)]
    pub agent: SavedAgent,
    /// Milliseconds since 1970: when it was made or last ended a turn.
    #[serde(default)]
    pub updated: f64,
    /// It ended a turn the person hasn't looked at since.
    #[serde(default)]
    pub unseen: bool,
}

pub fn default_file() -> PathBuf {
    titan_core::paths::support_dir().join("titand").join("state.json")
}

pub fn load(file: &Path) -> Option<Stored> {
    let data = std::fs::read(file).ok()?;
    let stored: Stored = serde_json::from_slice(&data).ok()?;
    (stored.version == VERSION).then_some(stored)
}

pub fn encode(stored: &Stored) -> Vec<u8> {
    serde_json::to_vec_pretty(stored).unwrap_or_default()
}

pub fn write(data: &[u8], file: &Path) -> std::io::Result<()> {
    SavedState::write(data, file)
}

/// Titan GPUI's conversations, to resume here, with no process to attach.
/// Its workers stay behind (their parents' reports are Titan's business);
/// a Space's agent comes as a plain conversation for now.
pub fn import(gpui_state: &Path) -> Vec<Stored1> {
    let Some(state) = SavedState::load_from(gpui_state) else { return Vec::new() };
    let now = crate::wire::now_ms();
    state
        .agents()
        .filter(|a| a.conversation.is_some() && !matches!(a.role, Some(SavedRole::Worker { .. })))
        .map(|a| {
            let mut agent = a.clone();
            agent.daemon_id = None;
            agent.daemon_at = None;
            agent.role = None;
            agent.owed_report = None;
            agent.schedules.clear();
            agent.worktree = None;
            Stored1 { agent, updated: now, unseen: false }
        })
        .collect()
}
