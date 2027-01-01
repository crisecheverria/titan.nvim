//! A sandboxed session (a Space's, `spaces.rs`): where it may read and
//! write, and how Claude is started in it. Kept apart from Spaces so what
//! saves and starts sessions needs only these.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// A Space's agent, or one of its workers, in the sandbox: what it may read
/// and write. Kept with the session, so one brought back is sandboxed again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sandbox {
    #[serde(rename = "spaceID")]
    pub space_id: String,
    /// The checkout it may write: the Space's worktree, or a worker's own.
    pub folder: String,
    /// The repository's git folder, when `folder` is a worktree whose
    /// commits land there.
    #[serde(rename = "gitDir")]
    pub git_dir: Option<String>,
    /// The worktree's own folder in `git_dir` (its HEAD and index).
    #[serde(rename = "worktreeGitDir")]
    pub worktree_git_dir: Option<String>,
    /// The one branch it may move.
    pub branch: Option<String>,
    /// Files .worktreeinclude linked from the main checkout: read only.
    #[serde(default)]
    pub linked: Vec<String>,
    /// The Claude account the Space was made on, for its token.
    #[serde(rename = "accountName")]
    pub account_name: Option<String>,
    /// A solo Space's worker started outside the sandbox.
    #[serde(default)]
    pub outside: bool,
    /// The Space's note, the one file outside the checkout it may read and
    /// write (`space_notes::sandbox_path`). Found at each start, never kept:
    /// what is at its path may have become a link since.
    #[serde(skip)]
    pub note: Option<String>,
}

/// How Claude is started in the sandbox.
#[derive(Clone, Debug, PartialEq)]
pub struct Launch {
    pub executable: PathBuf,
    /// srt's own, ending with `--` and claude's path: claude's arguments follow.
    pub prefix: Vec<String>,
    pub environment: BTreeMap<String, String>,
    /// Taken out of the environment.
    pub removed: Vec<String>,
}

pub(crate) fn unique(items: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    items.into_iter().filter(|i| seen.insert(i.clone())).collect()
}

/// Host names as the owner typed them, one per line or comma: no scheme,
/// no path, no spaces.
pub fn clean_hosts(hosts: &[String]) -> Vec<String> {
    unique(
        hosts
            .iter()
            .flat_map(|h| h.split([',', '\n', ' ']).map(str::to_string).collect::<Vec<_>>())
            .map(|word| {
                let mut host = word.trim().to_lowercase();
                if let Some(at) = host.find("://") {
                    host = host[at + 3..].to_string();
                }
                if let Some(slash) = host.find('/') {
                    host.truncate(slash);
                }
                host
            })
            .filter(|h| !h.is_empty() && h.chars().all(|c| c.is_alphanumeric() || "-.*:[]".contains(c)))
            .collect(),
    )
}
