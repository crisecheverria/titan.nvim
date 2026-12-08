//! Where `claude` is (Swift's `ClaudeExecutable`). A GUI launch gets
//! launchd's PATH, which has none of the places people install it, so in
//! order: `claude-path` from the config; our PATH and the installers'
//! usual places; then the login shell's PATH, asked once.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::paths::home_dir;

pub const NOT_FOUND: &str = "Titan can't find Claude Code (`claude`). Install it \
(https://docs.claude.com/en/docs/claude-code/setup), or tell Titan where it is with \
`claude-path = /path/to/claude` in the config (~/.config/titan/config). \
In a terminal, `command -v claude` prints where it is.";

pub fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Where installers and Node version managers put `claude`.
pub fn fixed_dirs(home: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = [
        ".local/bin",
        ".claude/local",
        ".npm-global/bin",
        ".npm-packages/bin",
        ".volta/bin",
        ".bun/bin",
        ".local/share/mise/shims",
        ".asdf/shims",
    ]
    .iter()
    .map(|d| home.join(d))
    .collect();
    dirs.insert(1, "/opt/homebrew/bin".into());
    dirs.insert(2, "/usr/local/bin".into());
    // nvm, newest Node first.
    if let Ok(entries) = std::fs::read_dir(home.join(".nvm/versions/node")) {
        let mut versions: Vec<String> = entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        versions.sort_by_key(|v| std::cmp::Reverse(version_key(v)));
        dirs.extend(versions.into_iter().map(|v| home.join(".nvm/versions/node").join(v).join("bin")));
    }
    dirs
}

fn version_key(v: &str) -> Vec<u64> {
    v.trim_start_matches('v').split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

/// The login shell's PATH, asked once (it can take a while: call it off
/// the main thread, or `warm()` at launch).
static LOGIN_PATH: OnceLock<Option<String>> = OnceLock::new();

pub fn login_shell_path() -> Option<&'static str> {
    LOGIN_PATH.get_or_init(|| ask_shell(&std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into()), std::time::Duration::from_secs(5))).as_deref()
}

const PATH_MARK: &str = "__TITAN_PATH__";

/// The PATH from `shell`'s login and interactive startup (Swift's
/// `LoginShell.ask`): interactive too, since PATH is often set in .zshrc,
/// which a login shell alone doesn't read. Read from between markers, so
/// whatever the startup prints doesn't matter; killed after `timeout`.
fn ask_shell(shell: &str, timeout: std::time::Duration) -> Option<String> {
    use std::io::Read;
    let mut child = std::process::Command::new(shell)
        .args(["-ilc", &format!("printf '\\n{PATH_MARK}%s\\n' \"$PATH\"")])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    // Read on a thread of its own: something the startup left running can
    // hold the pipe open after the shell is gone.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stdout.read_to_string(&mut text);
        let _ = tx.send(text);
    });
    let Ok(text) = rx.recv_timeout(timeout) else {
        // SIGKILL: an interactive zsh ignores SIGTERM.
        let _ = child.kill();
        let _ = child.wait();
        return None;
    };
    let _ = child.wait();
    parse_path(&text)
}

fn parse_path(text: &str) -> Option<String> {
    let line = text.lines().rev().find(|l| l.starts_with(PATH_MARK))?;
    let path = &line[PATH_MARK.len()..];
    (!path.is_empty()).then(|| path.to_string())
}

/// Look once in the background, so a session needing the login shell's
/// answer has it.
pub fn warm() {
    std::thread::spawn(|| {
        let _ = find("claude", None);
        // Asked of the shell even when claude was found without it: a
        // session's PATH is made from it when it starts, on the main thread.
        let _ = login_shell_path();
    });
}

/// `name` (claude, or another agent's command) as an absolute path.
pub fn find(name: &str, configured: Option<&Path>) -> Option<PathBuf> {
    if let Some(c) = configured.filter(|c| is_executable(c)) {
        return Some(c.to_path_buf());
    }
    let own = std::env::var("PATH").unwrap_or_default();
    let dirs = own.split(':').filter(|d| !d.is_empty()).map(PathBuf::from).chain(fixed_dirs(&home_dir()));
    for dir in dirs {
        let candidate = dir.join(name);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    login_shell_path()?.split(':').map(|d| Path::new(d).join(name)).find(|c| is_executable(c))
}

/// Our PATH and the usual places only: never waits on the login shell.
pub fn find_quick(name: &str) -> Option<PathBuf> {
    let own = std::env::var("PATH").unwrap_or_default();
    let home = home_dir();
    own.split(':')
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .chain(fixed_dirs(&home))
        .chain([home.join(".cargo/bin"), "/usr/bin".into()])
        .map(|d| d.join(name))
        .find(|c| is_executable(c))
}

/// The PATH to start it with: an npm install is a node script, and node is
/// beside it; the login shell's PATH for the rest.
pub fn environment_path(executable: &Path, current: Option<&str>) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(dir) = executable.parent() {
        parts.push(dir.to_string_lossy().into_owned());
    }
    // Only if already asked: this runs on the main thread.
    let login = LOGIN_PATH.get().and_then(|p| p.as_deref());
    for source in [current, login].into_iter().flatten() {
        for p in source.split(':').filter(|p| !p.is_empty()) {
            if !parts.iter().any(|q| q == p) {
                parts.push(p.to_string());
            }
        }
    }
    parts.join(":")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_path_between_markers() {
        assert_eq!(parse_path("welcome!\n__TITAN_PATH__/a:/b\nbye\n").as_deref(), Some("/a:/b"));
        assert_eq!(parse_path("__TITAN_PATH__\n"), None);
        assert_eq!(parse_path("nothing"), None);
    }

    #[test]
    fn asks_an_interactive_login_shell() {
        // sh -i -l -c: what an rc file would add shows; the marker line wins.
        let got = ask_shell("/bin/sh", std::time::Duration::from_secs(5));
        assert!(got.is_some_and(|p| p.contains("/usr/bin")));
    }
}
