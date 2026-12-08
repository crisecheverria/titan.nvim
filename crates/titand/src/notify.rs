//! macOS notifications for titand's sessions, as Titan GPUI posts them: a
//! session needs the person, or finished, while no Neovim of theirs has the
//! focus. One per session, a newer one replacing the older; looking at the
//! session takes it away.
//!
//! titand is no app bundle, so it can't post through the notification
//! centre itself: `terminal-notifier` does, and clicking one runs
//! `titand show <session>`, which brings Rex forward on the Neovim used last
//! and opens that session's feed there. Without terminal-notifier,
//! `osascript` posts one that does nothing when clicked. Elsewhere,
//! `notify-send` posts one (freedesktop notifications), also not clickable.
//!
//! `TITAND_NOTIFY` names the command in terminal-notifier's place (a test's
//! stand-in); `off` turns notifications off.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Rex, brought forward when a notification is clicked.
const REX_APP: &str = "com.superlogical.rex";

#[derive(Clone, Debug, PartialEq)]
pub enum Notifier {
    /// terminal-notifier, or a stand-in that takes its arguments.
    Clickable(PathBuf),
    /// osascript's `display notification`.
    Plain,
    /// notify-send, where there is no macOS.
    Desktop(PathBuf),
}

impl Notifier {
    pub fn find() -> Option<Notifier> {
        match std::env::var("TITAND_NOTIFY") {
            Ok(v) if v == "off" => return None,
            Ok(v) if !v.is_empty() => return Some(Notifier::Clickable(v.into())),
            _ => {}
        }
        if !cfg!(target_os = "macos") {
            return titan_core::executable::find("notify-send", None).map(Notifier::Desktop);
        }
        Some(titan_core::executable::find("terminal-notifier", None).map(Notifier::Clickable).unwrap_or(Notifier::Plain))
    }

    /// Posts `body` under `title` for session `key`; clicking it runs
    /// `on_click` (a shell command).
    pub fn post(&self, key: &str, title: &str, body: &str, on_click: &str) {
        let mut command = match self {
            Notifier::Clickable(program) => {
                let mut c = Command::new(program);
                c.args(["-group", &group(key), "-title", "Titan", "-subtitle", title, "-message", body, "-activate", REX_APP, "-execute", on_click]);
                c
            }
            Notifier::Plain => {
                let mut c = Command::new("osascript");
                c.args(["-e", "on run argv", "-e", "display notification (item 1 of argv) with title \"Titan\" subtitle (item 2 of argv)", "-e", "end run", body, title]);
                c
            }
            Notifier::Desktop(program) => {
                let mut c = Command::new(program);
                // The newer one of a session replaces the older, where the
                // notification server knows the hint.
                c.args(["--app-name=Titan", &format!("--hint=string:x-canonical-private-synchronous:{}", group(key)), &format!("Titan · {title}"), body]);
                c
            }
        };
        run(&mut command);
    }

    /// Takes away the session's notification, once it has been looked at.
    pub fn remove(&self, key: &str) {
        if let Notifier::Clickable(program) = self {
            run(Command::new(program).args(["-remove", &group(key)]));
        }
    }
}

fn group(key: &str) -> String {
    format!("titand-{key}")
}

/// Off the main loop: started, and waited for on a thread of its own.
fn run(command: &mut Command) {
    if let Ok(mut child) = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        std::thread::spawn(move || child.wait());
    }
}

/// The shell command a click runs: `titand --socket SOCKET show KEY`.
pub fn on_click(socket: &Path, key: &str) -> String {
    let exe = std::env::current_exe().unwrap_or_else(|_| "titand".into());
    format!("{} --socket {} show {}", quote(&exe.to_string_lossy()), quote(&socket.to_string_lossy()), quote(key))
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_runs_titand_show_with_paths_quoted() {
        let cmd = on_click(Path::new("/Users/me/Library/Application Support/Titan GPUI/titand.sock"), "abc");
        assert!(cmd.ends_with(" --socket '/Users/me/Library/Application Support/Titan GPUI/titand.sock' show 'abc'"), "{cmd}");
        assert_eq!(quote("it's"), r"'it'\''s'");
    }
}
