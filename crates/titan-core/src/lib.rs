//! Titan's core, without a window: Claude sessions over stream-json, the
//! feed they build, transcripts, and where things live on disk.
//!
//! Ported from Swift Titan's TitanCore (`AgentSession.swift`,
//! `FeedParsing.swift`, `ClaudeHome.swift`, `ClaudeExecutable.swift`).

pub mod accounts;
pub mod acp;
pub mod actions;
pub mod agentd;
pub mod browser;
pub use titan_engine::big_model;
pub use titan_engine::brain;
pub use titan_engine::compact_ahead;
pub mod config;
pub mod control;
pub use titan_engine::executable;
pub mod export;
pub use titan_engine::feed;
pub use titan_engine::fix_english;
pub use titan_engine::free_tools;
pub use titan_engine::local_model;
pub use titan_engine::quick_ask;
pub use titan_engine::summary;
pub mod inbox;
pub use titan_engine::home;
pub use titan_engine::keep_awake;
pub mod manual;
pub mod mentions;
pub use titan_engine::paths;
pub use titan_engine::process;
pub use titan_engine::profile;
pub mod pi;
pub use titan_engine::rate_limits;
pub mod running;
pub mod sandbox;
pub use titan_engine::redaction;
pub mod resume;
pub mod session;
pub mod session_tools;
pub use titan_engine::slash;
pub use titan_engine::taint;
pub mod state;
pub use titan_engine::document_tool;
pub use titan_engine::reminder_tool;
pub use titan_engine::terminal_tool;
pub use titan_engine::where_is;
pub mod transcript;
pub mod triggers;
pub mod workers;
pub mod workflows;
pub mod worker_tags;
pub mod worktree;

pub use feed::{BlockedAction, FeedItem, ItemKind, PermissionRequest, RequestStatus};
pub use home::ClaudeHome;
pub use profile::PaneProfile;
pub use session::{AgentSession, AgentState, Effort, PermissionAnswer, PermissionMode, SessionEvent};

/// Titan's additions to titan-engine (`titan_engine::hooks`). Called first
/// thing in each of Titan's programs, before anything reads them.
pub fn init() {
    titan_engine::hooks::set(titan_engine::hooks::Hooks { card_tools: vec![workers::START_TOOL] });
}

