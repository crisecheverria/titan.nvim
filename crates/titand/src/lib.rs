//! titand: Titan with no window. It hosts Claude sessions (in titan-agentd,
//! so they outlive it), keeps them across restarts, and serves their feeds
//! and what needs the person to any number of clients over a Unix socket,
//! one JSON object a line each way. Neovim is the client it is made for
//! (apps/titan-nvim); Rex holds the shells.

pub mod browser;
pub mod export;
pub mod host;
pub mod inbox;
pub mod notify;
pub mod pace;
pub mod panes;
pub mod rex;
pub mod spaces;
pub mod store;
pub mod tools;
pub mod triggers;
pub mod wire;

/// Where titand listens: `TITAND_SOCKET`, else `titand.sock` in Titan's
/// support folder.
pub fn socket_path() -> std::path::PathBuf {
    match std::env::var_os("TITAND_SOCKET").filter(|s| !s.is_empty()) {
        Some(s) => s.into(),
        None => titan_core::paths::support_dir().join("titand.sock"),
    }
}
