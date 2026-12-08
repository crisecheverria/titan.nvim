//! One Claude Code configuration root (Swift's `ClaudeHome`).
//!
//! Claude keeps transcripts under `<root>/projects` and per-folder trust
//! flags in a `.claude.json`. `CLAUDE_CONFIG_DIR` moves both; unset, the
//! transcripts are in `~/.claude/projects` but the JSON stays at
//! `~/.claude.json`. A resumed session must run under the root its
//! transcript lives in, or `claude --resume` finds nothing.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::paths::home_dir;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ClaudeHome {
    pub root: PathBuf,
    /// None for the default root, where `CLAUDE_CONFIG_DIR` must stay unset
    /// (set to the default path it would move the config file).
    pub config_dir_override: Option<PathBuf>,
}

impl ClaudeHome {
    pub fn default_root() -> Self {
        Self { root: home_dir().join(".claude"), config_dir_override: None }
    }

    /// A root of its own (an account, a test's temporary folder).
    pub fn at(dir: impl Into<PathBuf>) -> Self {
        let dir = dir.into();
        Self { root: dir.clone(), config_dir_override: Some(dir) }
    }

    /// What a child started now would use.
    pub fn current() -> Self {
        match std::env::var_os("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty()) {
            Some(dir) => Self::at(PathBuf::from(dir)),
            None => Self::default_root(),
        }
    }

    pub fn projects_dir(&self) -> PathBuf {
        self.root.join("projects")
    }

    pub fn config_file(&self) -> PathBuf {
        match &self.config_dir_override {
            Some(_) => self.root.join(".claude.json"),
            None => home_dir().join(".claude.json"),
        }
    }

    /// settings.json under this root; empty when absent.
    pub fn settings(&self) -> Map<String, Value> {
        read_object(&self.root.join("settings.json")).unwrap_or_default()
    }

    /// The environment a child needs to use this root.
    pub fn apply(&self, env: &mut HashMap<String, String>) {
        match &self.config_dir_override {
            Some(dir) => {
                env.insert("CLAUDE_CONFIG_DIR".into(), dir.to_string_lossy().into_owned());
            }
            None => {
                env.remove("CLAUDE_CONFIG_DIR");
            }
        }
    }

    /// Without the trust flag Claude ignores `permissions.allow` rules. The
    /// TUI asks once in a dialog; stream-json has none, so Titan checks.
    /// Trust inherits downward.
    pub fn is_trusted(&self, path: &Path) -> bool {
        let Some(root) = read_object(&self.config_file()) else { return false };
        let Some(projects) = root.get("projects").and_then(Value::as_object) else { return false };
        let mut candidate = normalize(path);
        loop {
            let key = candidate.to_string_lossy();
            if key.is_empty() || key == "/" {
                return false;
            }
            if projects.get(key.as_ref()).and_then(|e| e.get("hasTrustDialogAccepted")).and_then(Value::as_bool) == Some(true) {
                return true;
            }
            if !candidate.pop() {
                return false;
            }
        }
    }

    /// Set the flag as Claude Code's own dialog does, keeping everything
    /// else in the file. Read just before writing, replaced atomically.
    pub fn trust(&self, path: &Path) -> std::io::Result<()> {
        self.edit_projects(|projects| {
            let key = normalize(path).to_string_lossy().into_owned();
            let entry = projects.entry(key).or_insert_with(|| Value::Object(Map::new()));
            if let Some(entry) = entry.as_object_mut() {
                entry.insert("hasTrustDialogAccepted".into(), Value::Bool(true));
            }
        })
    }

    /// Undo a trust only ever meant to be temporary (tests).
    pub fn untrust(&self, path: &Path) -> std::io::Result<()> {
        self.edit_projects(|projects| {
            projects.remove(normalize(path).to_string_lossy().as_ref());
        })
    }

    fn edit_projects(&self, change: impl FnOnce(&mut Map<String, Value>)) -> std::io::Result<()> {
        let file = self.config_file();
        let mut root = read_object(&file).unwrap_or_default();
        let projects = root.entry("projects").or_insert_with(|| Value::Object(Map::new()));
        if !projects.is_object() {
            *projects = Value::Object(Map::new());
        }
        change(projects.as_object_mut().unwrap());
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(&Value::Object(root)).map_err(std::io::Error::other)?;
        let temp = file.with_extension(format!("json.titan-{}", std::process::id()));
        std::fs::write(&temp, text)?;
        std::fs::rename(&temp, &file)
    }
}

fn read_object(path: &Path) -> Option<Map<String, Value>> {
    let text = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str(&text).ok()? {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

/// Symlinks resolved (`/tmp` is `/private/tmp`), as Claude records it.
fn normalize(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trust_round_trip_keeps_other_keys() {
        let dir = std::env::temp_dir().join(format!("titan-home-{}", std::process::id()));
        let project = dir.join("project/sub");
        std::fs::create_dir_all(&project).unwrap();
        let home = ClaudeHome::at(&dir);
        std::fs::write(home.config_file(), r#"{"numStartups": 3}"#).unwrap();
        assert!(!home.is_trusted(&project));
        home.trust(&dir.join("project")).unwrap();
        assert!(home.is_trusted(&project), "trust inherits downward");
        let text = std::fs::read_to_string(home.config_file()).unwrap();
        assert!(text.contains("numStartups"));
        home.untrust(&dir.join("project")).unwrap();
        assert!(!home.is_trusted(&project));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
