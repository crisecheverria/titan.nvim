//! Where Titan keeps its own state, under its old name (Titan GPUI) so
//! nothing has to move. Never Titan Swift's
//! (`~/Library/Application Support/Titan`): both apps run side by side, and
//! its `state.json`, sockets and `benji.json` have one owner.

use std::path::PathBuf;

/// `TITAN_GPUI_SUPPORT_DIR`, else `~/Library/Application Support/Titan GPUI`
/// on macOS and `$XDG_DATA_HOME/titan-gpui` elsewhere. Created on first use.
pub fn support_dir() -> PathBuf {
    let dir = support_dir_path();
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Where `support_dir` is, without making it: for a socket of Titan's that
/// another app (Benji) only looks for, so a Mac without Titan gets no
/// folder of Titan's.
pub fn support_dir_path() -> PathBuf {
    if let Some(dir) = std::env::var_os("TITAN_GPUI_SUPPORT_DIR").filter(|d| !d.is_empty()) {
        PathBuf::from(dir)
    } else if cfg!(target_os = "macos") {
        home_dir().join("Library/Application Support/Titan GPUI")
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .filter(|d| !d.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home_dir().join(".local/share"))
            .join("titan-gpui")
    }
}

/// Benji's own: `BENJI_SUPPORT_DIR`, else `~/Library/Application
/// Support/Benji` on macOS and `$XDG_DATA_HOME/benji` elsewhere. Created
/// on first use. Its sockets and session daemon stay in `support_dir`,
/// where Titan and the sessions they run find them.
pub fn benji_dir() -> PathBuf {
    let dir = if let Some(dir) = std::env::var_os("BENJI_SUPPORT_DIR").filter(|d| !d.is_empty()) {
        PathBuf::from(dir)
    } else if cfg!(target_os = "macos") {
        home_dir().join("Library/Application Support/Benji")
    } else {
        std::env::var_os("XDG_DATA_HOME").filter(|d| !d.is_empty()).map(PathBuf::from).unwrap_or_else(|| home_dir().join(".local/share")).join("benji")
    };
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

/// `~` for the home folder in a path shown to people.
pub fn display(path: &str) -> String {
    let home = home_dir();
    let home = home.to_string_lossy();
    if path == home {
        "~".into()
    } else if let Some(rest) = path.strip_prefix(&format!("{home}/")) {
        format!("~/{rest}")
    } else {
        path.to_string()
    }
}
