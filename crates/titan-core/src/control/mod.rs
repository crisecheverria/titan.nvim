//! The control plane (Step 5): `titan do` over `control.sock`, the agent
//! tools over `browser.sock`, the MCP helper Claude starts, and who may use
//! which pane. Ported from Swift Titan's `RemoteControl.swift`,
//! `RemoteAccess.swift`, `LineSocketServer.swift`, `BrowserTools.swift` and
//! `TitanPtyd/BrowserMCP.swift`.
//!
//! Both sockets live in the GPUI app's own support folder
//! (`paths::support_dir`), never Swift Titan's: two apps answering for one
//! pane would fight.

pub mod access;
pub mod benji_mcp;
pub mod mcp;
pub mod peer;
pub mod socket;
pub mod tools;
pub mod wire;

use std::path::PathBuf;

/// `control.sock` in the support folder (made by whoever listens there).
pub fn control_socket() -> PathBuf {
    crate::paths::support_dir_path().join("control.sock")
}

/// `assistant.sock` in Benji's folder: Benji, for the tools its sessions'
/// helper hands over (terminal_run).
pub fn assistant_socket() -> PathBuf {
    crate::paths::benji_dir().join("assistant.sock")
}

/// Where `assistant.sock` was before Benji had a folder of its own: the
/// helpers of Benji's sessions from then still call it there.
pub fn assistant_socket_before() -> PathBuf {
    crate::paths::support_dir_path().join("assistant.sock")
}

/// `browser.sock` in the support folder (made by whoever listens there).
pub fn browser_socket() -> PathBuf {
    crate::paths::support_dir_path().join("browser.sock")
}

/// What a shell or a Claude process Titan starts gets, so `titan do` from it
/// acts on its own pane in this Titan: the pane, by a key that lasts as long
/// as the pane; this Titan's sockets; and the folder with the `titan`
/// command, last on the PATH so it never shadows one of the person's own.
pub fn environment(pane: &str, path: Option<&str>, bin: Option<&std::path::Path>) -> Vec<(String, String)> {
    let mut env = vec![
        ("TITAN_PANE".to_string(), pane.to_string()),
        ("TITAN_SOCKET".to_string(), control_socket().to_string_lossy().into_owned()),
        ("TITAN_BROWSER_SOCKET".to_string(), browser_socket().to_string_lossy().into_owned()),
    ];
    if let Some(bin) = bin {
        let bin = bin.to_string_lossy().into_owned();
        let current = path.unwrap_or("");
        let dirs: Vec<&str> = current.split(':').filter(|d| !d.is_empty()).collect();
        let joined = if dirs.contains(&bin.as_str()) {
            current.to_string()
        } else {
            dirs.into_iter().chain(std::iter::once(bin.as_str())).collect::<Vec<_>>().join(":")
        };
        env.push(("PATH".to_string(), joined));
    }
    env
}

/// The folder holding the `titan` and `titan-mcp` commands: beside this
/// executable (a cargo build puts all three in `target/<profile>`), else
/// `TITAN_GPUI_BIN`. None when they aren't there.
pub fn bin_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("TITAN_GPUI_BIN").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    dir.join("titan-mcp").is_file().then(|| dir.to_path_buf())
}

/// The MCP helper, when it is built.
pub fn helper() -> Option<PathBuf> {
    bin_dir().map(|d| d.join("titan-mcp")).filter(|p| p.is_file())
}

pub use titan_engine::new_key;
