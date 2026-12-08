//! Where titand's sessions get their shells: Rex, asked with Rex's own
//! command (`rex`, from the server it installs), as Benji asks it, or tmux,
//! when Neovim runs inside it. A block (a tmux pane) is a pane: `split`
//! opens one, `capture` reads it, `send` types into it, `focus` brings it
//! forward, and `status` says whether its program still runs and how it
//! ended.
//!
//! tmux is used when titand runs inside it (`TMUX`, as Neovim passes it
//! on), else Rex when installed, else tmux when installed.
//!
//! `TITAND_REX` names another command in Rex's place (a test's stand-in);
//! `TITAND_TMUX` another tmux, which is then used.

use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Rex,
    Tmux,
}

#[derive(Clone, Debug)]
pub struct Rex {
    program: PathBuf,
    pub kind: Kind,
}

/// Where a block's program is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub running: bool,
    pub exit_code: Option<i32>,
    /// The program in front, by name ("zsh", "npm").
    pub program: Option<String>,
    /// How the last command ended, as Rex said it (JSON): a new one, when
    /// it changes.
    pub last_exit: Option<String>,
}

/// Shells: what tmux shows in front when nothing runs in a pane.
const SHELLS: &[&str] = &["bash", "zsh", "fish", "sh", "dash", "ksh", "nu", "tcsh"];

impl Rex {
    pub fn find() -> Option<Rex> {
        if let Some(given) = std::env::var_os("TITAND_REX").filter(|p| !p.is_empty()) {
            return Some(Rex { program: given.into(), kind: Kind::Rex });
        }
        if let Some(given) = std::env::var_os("TITAND_TMUX").filter(|p| !p.is_empty()) {
            return Some(Rex { program: given.into(), kind: Kind::Tmux });
        }
        let tmux = || titan_core::executable::find("tmux", None).map(|program| Rex { program, kind: Kind::Tmux });
        if std::env::var_os("TMUX").is_some_and(|t| !t.is_empty()) {
            if let Some(tmux) = tmux() {
                return Some(tmux);
            }
        }
        let at = titan_core::paths::home_dir()
            .join("Library/Application Support/com.superlogical.rex/RexServer/Versions/Current/Rex Server.app/Contents/MacOS/rex");
        if at.is_file() {
            return Some(Rex { program: at, kind: Kind::Rex });
        }
        tmux()
    }

    /// tmux, as `program` (a stand-in, or one on another server).
    pub fn tmux(program: PathBuf) -> Rex {
        Rex { program, kind: Kind::Tmux }
    }

    /// Its name, as the person knows it.
    pub fn name(&self) -> &'static str {
        match self.kind {
            Kind::Rex => "Rex",
            Kind::Tmux => "tmux",
        }
    }

    /// The field of Neovim's `here` and `focus` that names its own block:
    /// REX_BLOCK in Rex, TMUX_PANE in tmux.
    pub fn anchor_field(&self) -> &'static str {
        match self.kind {
            Kind::Rex => "rex_block",
            Kind::Tmux => "tmux_pane",
        }
    }

    /// Asks Rex, never starting a server that isn't running; or tmux.
    fn run(&self, args: &[&str]) -> Result<String, String> {
        let mut command = Command::new(&self.program);
        if self.kind == Kind::Rex {
            command.args(["--autostart=false", "--timeout", "5s", "--color", "never"]);
        }
        let out = command.args(args).output().map_err(|e| format!("{} couldn't be asked: {e}", self.name()))?;
        if !out.status.success() {
            let said = String::from_utf8_lossy(&out.stderr);
            let why = said.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("it gave no reason");
            return Err(format!("{} said: {why}", self.name()));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// A new block beside `anchor` (the focused one when none), in `cwd`,
    /// running `command` through the login shell, or a shell. It stays open
    /// when its command ends, so what it printed can still be read. Its id.
    /// `direction`: right, left, below or above.
    pub fn split(&self, anchor: Option<&str>, direction: &str, cwd: Option<&str>, label: &str, command: Option<&str>) -> Result<String, String> {
        if self.kind == Kind::Tmux {
            return self.tmux_split(anchor, direction, cwd, label, command);
        }
        let mut args = vec!["split", "--json", "--focus=false", "--split", direction, "--label", label];
        if let Some(anchor) = anchor {
            args.extend(["-b", anchor]);
        }
        if let Some(cwd) = cwd {
            args.extend(["-c", cwd]);
        }
        if let Some(command) = command {
            // Its PATH as the person's shell sets it, ~/.zshrc too; the
            // words as typed, through sh.
            args.extend(["--keep-open", "--interactive", "--", "/bin/sh", "-c", command]);
        }
        let said: Value = serde_json::from_str(&self.run(&args)?).map_err(|_| "Rex's answer couldn't be read.".to_string())?;
        said["block_ids"][0].as_str().map(String::from).ok_or_else(|| "Rex opened no block.".to_string())
    }

    fn tmux_split(&self, anchor: Option<&str>, direction: &str, cwd: Option<&str>, label: &str, command: Option<&str>) -> Result<String, String> {
        let mut args = vec!["split-window", "-d", "-P", "-F", "#{pane_id}"];
        args.push(if matches!(direction, "below" | "above") { "-v" } else { "-h" });
        if matches!(direction, "left" | "above") {
            args.push("-b");
        }
        if let Some(anchor) = anchor {
            args.extend(["-t", anchor]);
        }
        if let Some(cwd) = cwd {
            args.extend(["-c", cwd]);
        }
        // The pane stays when its command ends (remain-on-exit, set from
        // inside before it runs), so what it printed and how it ended can
        // be read; the command runs in the person's shell, as they'd type it.
        let wrapped;
        if let Some(command) = command {
            wrapped = format!(
                "{} set-option -p -t \"$TMUX_PANE\" remain-on-exit on; exec \"${{SHELL:-/bin/sh}}\" -ic {}",
                quote(&self.program.to_string_lossy()),
                quote(command)
            );
            args.extend(["sh", "-c", &wrapped]);
        }
        let id = self.run(&args)?.trim().to_string();
        if id.is_empty() {
            return Err("tmux opened no pane.".into());
        }
        let _ = self.run(&["select-pane", "-t", &id, "-T", label]);
        Ok(id)
    }

    /// What the block shows, its scrollback too, without trailing blank lines.
    pub fn capture(&self, block: &str) -> Result<String, String> {
        match self.kind {
            Kind::Rex => self.run(&["capture", "-b", block, "--trim", "--unwrap"]),
            Kind::Tmux => {
                let shown = self.run(&["capture-pane", "-p", "-J", "-S", "-", "-t", block])?;
                let lines: Vec<&str> = shown.lines().map(str::trim_end).collect();
                let end = lines.iter().rposition(|l| !l.is_empty()).map_or(0, |i| i + 1);
                Ok(lines[..end].join("\n") + "\n")
            }
        }
    }

    pub fn send(&self, block: &str, text: &str) -> Result<(), String> {
        match self.kind {
            Kind::Rex => self.run(&["send", "-b", block, text]).map(|_| ()),
            Kind::Tmux => self.run(&["send-keys", "-t", block, "-l", text]).map(|_| ()),
        }
    }

    pub fn focus(&self, block: &str) -> Result<(), String> {
        match self.kind {
            Kind::Rex => self.run(&["focus", block]).map(|_| ()),
            Kind::Tmux => {
                self.run(&["select-window", "-t", block])?;
                self.run(&["select-pane", "-t", block]).map(|_| ())
            }
        }
    }

    pub fn close(&self, block: &str) -> Result<(), String> {
        match self.kind {
            Kind::Rex => self.run(&["block", "close", block]).map(|_| ()),
            Kind::Tmux => self.run(&["kill-pane", "-t", block]).map(|_| ()),
        }
    }

    pub fn status(&self, block: &str) -> Result<Status, String> {
        if self.kind == Kind::Tmux {
            let said = self.run(&["display-message", "-p", "-t", block, "#{pane_dead}|#{pane_dead_status}|#{pane_current_command}"])?;
            return Ok(tmux_status(said.trim()));
        }
        let said: Value = serde_json::from_str(&self.run(&["block", "call", "-b", block, "process"])?).map_err(|_| "Rex's answer couldn't be read.".to_string())?;
        Ok(Status {
            running: said["child"].is_object(),
            exit_code: said["last_exit"]["exit_code"].as_i64().map(|c| c as i32),
            program: said["foreground"]["name"].as_str().map(String::from),
            last_exit: Some(&said["last_exit"]).filter(|v| !v.is_null()).map(|v| v.to_string()),
        })
    }
}

/// tmux's `dead|status|command`: a pane whose command ended is dead, with
/// its exit status; a live one runs something when that isn't a shell.
fn tmux_status(said: &str) -> Status {
    let mut parts = said.splitn(3, '|');
    let dead = parts.next() == Some("1");
    let code = parts.next().and_then(|c| c.parse::<i32>().ok());
    let program = parts.next().filter(|p| !p.is_empty()).map(String::from);
    if dead {
        let code = code.unwrap_or(0);
        return Status { running: false, exit_code: Some(code), program, last_exit: Some(serde_json::json!({ "exit_code": code }).to_string()) };
    }
    let running = program.as_deref().is_some_and(|p| !SHELLS.contains(&p.trim_start_matches('-')));
    Status { running, exit_code: None, program, last_exit: None }
}

/// `text` as one word for sh.
fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tmux_pane_says_how_its_command_ended() {
        assert_eq!(tmux_status("1|2|npm"), Status { running: false, exit_code: Some(2), program: Some("npm".into()), last_exit: Some("{\"exit_code\":2}".into()) });
        assert!(tmux_status("0||npm").running);
        assert!(!tmux_status("0||zsh").running, "a shell waiting runs nothing");
        assert!(!tmux_status("0||-bash").running);
        assert_eq!(quote("it's"), "'it'\\''s'");
    }
}
