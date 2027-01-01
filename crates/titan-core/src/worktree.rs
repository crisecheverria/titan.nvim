//! A git worktree a Claude session works in, so two sessions on one
//! repository never touch each other's files or branches (Swift's
//! `Worktree`, `WorktreeInclude` and `GitSafety`). It lives beside the
//! repository, in `<repo>.worktrees/<branch>`, outside it so the project's
//! own tools, watchers and `git status` never see it.
//!
//! What git leaves out of a new worktree (`.env`, `node_modules`) comes in
//! from `.worktreeinclude` at the top of the main checkout: a folder is
//! linked, a file copied; `link ` or `copy ` before a path says which. Only
//! paths inside the repository that it ignores, and only where nothing is
//! in their place yet.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Worktree {
    /// The worktree's folder: the session's working folder.
    pub path: String,
    pub branch: String,
    /// The repository's main checkout.
    pub repository: String,
    /// The commit it started from.
    pub base: String,
    /// Whether the branch was made for it: only such a branch goes with the
    /// worktree, and only while nothing is committed on it.
    #[serde(rename = "madeBranch")]
    pub made_branch: bool,
    /// What `.worktreeinclude` linked in, relative to the repository. Not
    /// saved: it only says so once.
    #[serde(skip)]
    pub linked: Vec<String>,
}

/// git settings that keep a repository's own config from running anything:
/// no fsmonitor, no signature checks, and every filter driver it defines
/// doing nothing.
fn safe_arguments(directory: &str) -> Vec<String> {
    let mut args: Vec<String> = ["-c", "core.fsmonitor=false", "-c", "log.showSignature=false"].map(String::from).to_vec();
    for name in local_filters(directory) {
        args.extend(["-c".into(), format!("filter.{name}.clean=cat"), "-c".into(), format!("filter.{name}.smudge=cat"), "-c".into(), format!("filter.{name}.process=")]);
    }
    args
}

/// The filter drivers the repository's own config defines.
fn local_filters(directory: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for scope in ["--local", "--worktree"] {
        let Ok(out) = Command::new("git")
            .args(["-C", directory, "config", scope, "--includes", "--name-only", "--get-regexp", "^filter\\."])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        else {
            continue;
        };
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            // filter.NAME.KEY: NAME may hold dots, KEY never does.
            let rest = line.trim_start_matches("filter.");
            if let Some(dot) = rest.rfind('.') {
                names.insert(rest[..dot].to_string());
            }
        }
    }
    names
}

/// git's output, trimmed, or what it said on failure. `no_hooks`: no hooks
/// run (`worktree add` would run the repository's post-checkout).
pub fn git(arguments: &[&str], directory: &str, no_hooks: bool) -> Result<String, String> {
    let mut command = Command::new("git");
    command.args(safe_arguments(directory));
    if no_hooks {
        command.args(["-c", "core.hooksPath=/dev/null"]);
    }
    command.args(["-C", directory]).args(arguments);
    command.env("GIT_PAGER", "cat").env("GIT_TERMINAL_PROMPT", "0").stdin(Stdio::null());
    let out = command.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// A git command that only reads, for code that must leave a repository as
/// it is: it doesn't refresh the index, never fetches what a partial clone
/// lacks, and runs no hook. Its output is the caller's to take.
pub(crate) fn reading_git(arguments: &[&str], directory: &str) -> Command {
    let mut command = Command::new("git");
    command.arg("--no-optional-locks").args(safe_arguments(directory));
    command.args(["-c", "core.hooksPath=/dev/null", "-C", directory]).args(arguments);
    command.env("GIT_PAGER", "cat").env("GIT_TERMINAL_PROMPT", "0").env("GIT_NO_LAZY_FETCH", "1").stdin(Stdio::null());
    command
}

/// The top of the checkout `folder` is in, and the repository's main
/// checkout: from inside a worktree, the common git dir's parent.
pub fn locate(folder: &str) -> Result<(String, String), String> {
    let top = git(&["rev-parse", "--show-toplevel"], folder, false).map_err(|_| format!("{folder} is not in a git repository."))?;
    let common = git(&["rev-parse", "--path-format=absolute", "--git-common-dir"], &top, false).ok();
    let repository = common.and_then(|c| Path::new(&c).parent().map(|p| p.to_string_lossy().into_owned())).unwrap_or_else(|| top.clone());
    git(&["rev-parse", "--verify", "--quiet", "HEAD"], &top, false).map_err(|_| format!("The repository at {repository} has no commits yet."))?;
    Ok((top, repository))
}

/// git's common folder and the worktree's own, for a worktree; none for a
/// main checkout, whose git folder is inside it.
///
/// A worktree's are kept once found: they are asked for whenever a session
/// starts in it, on the main thread, and each asking is several git
/// commands. They are a worktree's for as long as it is there.
pub fn git_dirs(folder: &str) -> Option<(String, String)> {
    static FOUND: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, (String, String)>>> = std::sync::OnceLock::new();
    let found = FOUND.get_or_init(Default::default);
    if let Some(dirs) = found.lock().unwrap().get(folder).cloned() {
        // Still there: a worktree removed has no git folder of its own.
        if Path::new(&dirs.1).is_dir() {
            return Some(dirs);
        }
        found.lock().unwrap().remove(folder);
    }
    let common = git(&["rev-parse", "--path-format=absolute", "--git-common-dir"], folder, false).ok()?;
    let own = git(&["rev-parse", "--path-format=absolute", "--git-dir"], folder, false).ok()?;
    let dirs = (common != own).then_some((common, own))?;
    found.lock().unwrap().insert(folder.to_string(), dirs.clone());
    Some(dirs)
}

/// One checkout `git worktree list` names; the main one comes first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listed {
    pub path: String,
    /// Its commit; empty in a bare repository.
    pub head: String,
    /// None when detached.
    pub branch: Option<String>,
    pub bare: bool,
    pub locked: bool,
    /// Its folder is gone.
    pub prunable: bool,
}

/// `git worktree list --porcelain -z`: lines that end in NUL, an empty one
/// after each checkout.
pub(crate) fn parse_list(text: &str) -> Vec<Listed> {
    let mut found: Vec<Listed> = Vec::new();
    for line in text.split('\0') {
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        if key == "worktree" {
            found.push(Listed { path: value.into(), ..Default::default() });
        }
        let Some(tree) = found.last_mut() else { continue };
        match key {
            "HEAD" => tree.head = value.into(),
            "branch" => tree.branch = Some(value.trim_start_matches("refs/heads/").into()),
            "bare" => tree.bare = true,
            "locked" => tree.locked = true,
            "prunable" => tree.prunable = true,
            _ => {}
        }
    }
    found
}

/// What a new worktree starts on (Swift's `Worktree.Start`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Start {
    /// A local branch that is not checked out anywhere.
    Existing(String),
    /// A remote branch ("origin/feature/x"), checked out as the local branch
    /// that tracks it ("feature/x").
    Remote { name: String, local: String },
    /// A new branch with this name, from `from` ("origin/main", a branch, a
    /// commit), not tracking it.
    New { name: String, from: String },
}

/// One branch a worktree can start on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    /// "feature/x", or "origin/feature/x" for a remote one.
    pub name: String,
    /// For a remote one, the local branch it would become.
    pub local_name: String,
    pub is_remote: bool,
    /// The folder it is checked out in, the main checkout or a worktree.
    pub checked_out: Option<String>,
    /// Its last commit's time, seconds since 1970.
    pub date: Option<u64>,
}

/// The branches a worktree of a repository can start on (Swift's
/// `Worktree.Branches`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branches {
    /// The repository's main checkout.
    pub repository: String,
    /// The branch the folder asked from is on; none when detached.
    pub current: Option<String>,
    /// Where new branches start by default: the remote's default branch
    /// ("origin/main"), else `current`.
    pub default_base: Option<String>,
    /// Local branches, the most recently committed to first.
    pub local: Vec<Branch>,
    /// Remote branches with no local branch of the same name, likewise.
    pub remote: Vec<Branch>,
}

impl Branches {
    /// The bases a new branch can start from: the default, then the
    /// current branch when it differs.
    pub fn bases(&self) -> Vec<String> {
        let mut bases: Vec<String> = Vec::new();
        for base in [&self.default_base, &self.current].into_iter().flatten() {
            if !bases.contains(base) {
                bases.push(base.clone());
            }
        }
        bases
    }

    /// Whether `name` is a local branch, or a remote one's local name.
    pub fn has(&self, name: &str) -> bool {
        self.local.iter().chain(&self.remote).any(|b| b.local_name == name)
    }
}

/// The branches of the repository `folder` is in. Runs git: call it off
/// the main thread.
pub fn branches(folder: &str) -> Result<Branches, String> {
    let (top, repository) = locate(folder)?;
    let current = git(&["rev-parse", "--abbrev-ref", "HEAD"], &top, false).ok().filter(|b| b != "HEAD");
    let remotes: Vec<String> = git(&["remote"], &repository, false).unwrap_or_default().lines().map(String::from).collect();
    let origin_head = git(&["symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD"], &repository, false).ok().filter(|s| !s.is_empty());

    // Branch → the folder it is checked out in.
    let trees = parse_list(&git(&["worktree", "list", "--porcelain", "-z"], &repository, false).unwrap_or_default());
    let checked_out: std::collections::HashMap<String, String> = trees.into_iter().filter_map(|t| Some((t.branch?, t.path))).collect();

    let refs = git(&["for-each-ref", "--sort=-committerdate", "--format=%(refname)%09%(committerdate:unix)", "refs/heads", "refs/remotes"], &repository, false)
        .unwrap_or_default();
    let (mut local, mut remote) = (Vec::new(), Vec::new());
    for line in refs.lines() {
        let mut parts = line.splitn(2, '\t');
        let Some(reference) = parts.next() else { continue };
        let date = parts.next().and_then(|d| d.trim().parse().ok());
        if let Some(name) = reference.strip_prefix("refs/heads/") {
            local.push(Branch { name: name.into(), local_name: name.into(), is_remote: false, checked_out: checked_out.get(name).cloned(), date });
        } else if let Some(name) = reference.strip_prefix("refs/remotes/") {
            if name.ends_with("/HEAD") {
                continue;
            }
            let Some(owner) = remotes.iter().filter(|r| name.starts_with(&format!("{r}/"))).max_by_key(|r| r.len()) else { continue };
            let local_name = name[owner.len() + 1..].to_string();
            remote.push(Branch { name: name.into(), local_name, is_remote: true, checked_out: None, date });
        }
    }
    remote.retain(|r| !local.iter().any(|l| l.name == r.local_name));
    let default_base = origin_head.or_else(|| current.clone());
    Ok(Branches { repository, current, default_base, local, remote })
}

/// A worktree of the repository `folder` is in, on `branch` whatever it
/// is: a local branch nothing has checked out as it is, a remote one as the
/// local branch tracking it, else a new branch from HEAD. Slow on a big
/// repository: call it off the main thread.
pub fn on_branch(folder: &str, branch: &str) -> Result<Worktree, String> {
    let listed = branches(folder)?;
    if let Some(local) = listed.local.iter().find(|b| b.name == branch) {
        if let Some(place) = &local.checked_out {
            return Err(format!(
                "{branch} is checked out in {} already, and git allows a branch in one folder at a time: choose another branch, or switch that folder off it.",
                crate::paths::display(place)
            ));
        }
        return Worktree::start(folder, Start::Existing(branch.into()));
    }
    if let Some(remote) = listed.remote.iter().find(|b| b.local_name == branch || b.name == branch) {
        return Worktree::start(folder, Start::Remote { name: remote.name.clone(), local: remote.local_name.clone() });
    }
    Worktree::start(folder, Start::New { name: branch.into(), from: "HEAD".into() })
}

impl Worktree {
    /// A new worktree of the repository `folder` is in, on a new branch
    /// `name` from `base`. Slow on a big repository: call it off the main
    /// thread.
    pub fn create(folder: &str, name: &str, base: &str) -> Result<Worktree, String> {
        Self::start(folder, Start::New { name: name.into(), from: base.into() })
    }

    /// A new worktree of the repository `folder` is in, on the branch
    /// `start` says. Slow on a big repository: call it off the main thread.
    pub fn start(folder: &str, start: Start) -> Result<Worktree, String> {
        let (_, repository) = locate(folder)?;
        // A checkout would run the repository's own filters, from a config a
        // clone may have come with: refused rather than skipped.
        let filters = local_filters(&repository);
        if !filters.is_empty() {
            return Err(format!(
                "This repository’s own config defines git filters ({}). Titan won’t run them to check out a worktree; create it in a terminal.",
                filters.into_iter().collect::<Vec<_>>().join(", ")
            ));
        }
        let exists = |branch: &str| git(&["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")], &repository, false).is_ok();
        let (branch, made_branch) = match &start {
            Start::Existing(name) => {
                if !exists(name) {
                    return Err(format!("There is no branch {name}."));
                }
                (name.clone(), false)
            }
            // Fetched since the list was made, or made by hand: use it as it is.
            Start::Remote { local, .. } if exists(local) => return Self::start(folder, Start::Existing(local.clone())),
            Start::Remote { local, .. } => (local.clone(), true),
            Start::New { name, .. } => {
                if git(&["check-ref-format", "--branch", name], &repository, false).is_err() {
                    return Err(format!("“{name}” is not a valid branch name."));
                }
                if exists(name) {
                    return Err(format!("There is a branch {name} already: choose it instead."));
                }
                (name.clone(), true)
            }
        };
        let repo = Path::new(&repository);
        let parent = repo.parent().unwrap_or(repo).join(format!("{}.worktrees", repo.file_name().unwrap_or_default().to_string_lossy()));
        std::fs::create_dir_all(&parent).map_err(|e| e.to_string())?;
        let stem = branch.replace('/', "-");
        let mut leaf = stem.clone();
        let mut suffix = 2;
        while parent.join(&leaf).exists() {
            leaf = format!("{stem}-{suffix}");
            suffix += 1;
        }
        let path = parent.join(leaf).to_string_lossy().into_owned();
        let arguments: Vec<&str> = match &start {
            Start::Existing(name) => vec!["worktree", "add", &path, name],
            Start::Remote { name, local } => vec!["worktree", "add", "--track", "-b", local, &path, name],
            // Not tracking the base: from origin/main it would push to main.
            Start::New { name, from } => vec!["worktree", "add", "--no-track", "-b", name, &path, from],
        };
        git(&arguments, &repository, true).map_err(|e| format!("git worktree add failed: {e}"))?;
        let base = git(&["rev-parse", "HEAD"], &path, false).map_err(|_| format!("The worktree at {path} has no commit checked out."))?;
        let mut tree = Worktree { path: path.clone(), branch, repository: repository.clone(), base, made_branch, linked: Vec::new() };
        let mut entries = include_entries(&std::fs::read_to_string(repo.join(INCLUDE_FILE)).unwrap_or_default());
        // And what the config's worktree-include names for this repository.
        for path in configured_includes(&repository, &crate::config::Settings::load().worktree_includes) {
            if !entries.iter().any(|(p, _)| *p == path.0) {
                entries.push(path);
            }
        }
        if !entries.is_empty() {
            let report = bring_in(&entries, &repository, &path, |relative| git(&["check-ignore", "-q", "--", relative], &repository, false).is_ok());
            tree.linked = report.linked;
        }
        Ok(tree)
    }

    pub fn exists(&self) -> bool {
        Path::new(&self.path).exists()
    }

    /// Commits on its branch the repository's HEAD doesn't have.
    pub fn unmerged_commits(&self) -> Option<usize> {
        git(&["rev-list", "--count", &format!("HEAD..refs/heads/{}", self.branch)], &self.repository, false).ok()?.parse().ok()
    }

    /// How many of its files have changes not committed (new files too):
    /// what removing its folder throws away. None when git cannot tell.
    pub fn uncommitted(&self) -> Option<usize> {
        if !self.exists() {
            return Some(0);
        }
        git(&["status", "--porcelain", "--untracked-files=all"], &self.path, false).ok().map(|s| s.lines().filter(|l| !l.trim().is_empty()).count())
    }

    /// Whether closing it would lose anything: uncommitted files or
    /// unmerged commits. Yes when git cannot tell.
    pub fn holds_work(&self) -> bool {
        if self.exists() {
            match git(&["status", "--porcelain"], &self.path, false) {
                Ok(status) if !status.is_empty() => return true,
                Err(_) => return true,
                _ => {}
            }
        }
        self.unmerged_commits().is_none_or(|n| n > 0)
    }

    /// The branch made for it, gone, commits and all; one it didn't make
    /// stays. Best effort: a branch checked out elsewhere since is left.
    pub fn delete_branch(&self) {
        if self.made_branch {
            let _ = git(&["branch", "-D", &self.branch], &self.repository, false);
        }
    }

    /// What closing would lose; None when git cannot tell or the folder
    /// is gone (then it is left as it is, never guessed at).
    pub fn changes(&self) -> Option<Changes> {
        if !self.exists() {
            return None;
        }
        let status = git(&["status", "--porcelain"], &self.path, false).ok()?;
        let commits = git(&["rev-list", "--count", &format!("{}..HEAD", self.base)], &self.path, false).ok()?;
        let with_ignored = git(&["status", "--porcelain", "--ignored=matching", "-z"], &self.path, false).ok()?;
        let mut ignored: Vec<String> = with_ignored
            .split('\0')
            .filter_map(|e| e.strip_prefix("!! "))
            .filter(|e| self.would_be_lost(e))
            .map(String::from)
            .collect();
        ignored.sort();
        Some(Changes { uncommitted: status.lines().filter(|l| !l.is_empty()).count(), commits: commits.trim().parse().unwrap_or(0), ignored })
    }

    /// An ignored path in the worktree that exists nowhere else: not build
    /// output, not a link, not the same as the main checkout's.
    fn would_be_lost(&self, relative: &str) -> bool {
        let name = relative.trim_end_matches('/');
        if name.split('/').any(|part| REBUILT.contains(&part)) {
            return false;
        }
        let own = Path::new(&self.path).join(name);
        if own.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
            return false;
        }
        let original = Path::new(&self.repository).join(name);
        !(original.is_file() && own.is_file() && std::fs::read(&own).ok() == std::fs::read(&original).ok())
    }

    /// The worktree's folder, gone. A branch made for it with nothing
    /// committed on it goes too. `force` throws away uncommitted changes.
    pub fn remove(&self, force: bool) -> Result<(), String> {
        if self.exists() {
            if !force && !git(&["status", "--porcelain"], &self.path, false).unwrap_or_default().is_empty() {
                return Err(format!("{} has uncommitted changes that would be lost.", self.path));
            }
            let mut args = vec!["worktree", "remove"];
            if force {
                args.push("--force");
            }
            args.push(&self.path);
            git(&args, &self.repository, false).map_err(|e| format!("git worktree remove failed: {e}"))?;
        } else {
            let _ = git(&["worktree", "prune"], &self.repository, false);
        }
        if self.made_branch
            && git(&["rev-list", "--count", &format!("{}..refs/heads/{}", self.base, self.branch)], &self.repository, false).as_deref() == Ok("0")
        {
            let _ = git(&["branch", "-D", &self.branch], &self.repository, false);
        }
        Ok(())
    }
}

/// What a build or an installer makes, anywhere in a worktree: losing it
/// costs a rebuild, and asking about it would ask every time.
const REBUILT: &[&str] = &[
    "node_modules", ".build", "build", "dist", "target", "out", ".next", ".nuxt", ".turbo", ".cache", ".parcel-cache", ".gradle",
    ".swiftpm", "DerivedData", "Pods", "__pycache__", ".pytest_cache", ".mypy_cache", ".ruff_cache", ".venv", "venv", "coverage",
    ".DS_Store",
];

/// What is in a worktree that its branch doesn't hold.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// Files changed, added or deleted and not committed.
    pub uncommitted: usize,
    /// Commits made in it since it started (they stay on the branch).
    pub commits: usize,
    /// Ignored files that exist nowhere else; a folder ends in "/".
    pub ignored: Vec<String>,
}

impl Changes {
    /// Whether closing the session should ask before the folder goes.
    pub fn would_lose_files(&self) -> bool {
        self.uncommitted > 0 || !self.ignored.is_empty()
    }

    /// What closing would lose, in words: "2 uncommitted changes and 1
    /// ignored file (.env)".
    pub fn lost(&self) -> String {
        let mut parts = Vec::new();
        match self.uncommitted {
            0 => {}
            1 => parts.push("1 uncommitted change".to_string()),
            n => parts.push(format!("{n} uncommitted changes")),
        }
        if !self.ignored.is_empty() {
            let noun = if self.ignored.iter().any(|i| i.ends_with('/')) { "item" } else { "file" };
            let shown = self.ignored.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
            let more = if self.ignored.len() > 3 { format!(" and {} more", self.ignored.len() - 3) } else { String::new() };
            let plural = if self.ignored.len() == 1 { "" } else { "s" };
            parts.push(format!("{} ignored {noun}{plural} ({shown}{more})", self.ignored.len()));
        }
        parts.join(" and ")
    }
}

pub const INCLUDE_FILE: &str = ".worktreeinclude";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IncludeMode {
    Link,
    Copy,
    Either,
}

/// The lines of `.worktreeinclude`: `#` comments and blank lines left out.
pub fn include_entries(text: &str) -> Vec<(String, IncludeMode)> {
    text.lines()
        .filter_map(|raw| {
            let mut line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                return None;
            }
            let mut mode = IncludeMode::Either;
            for (word, which) in [("link ", IncludeMode::Link), ("copy ", IncludeMode::Copy)] {
                if let Some(rest) = line.strip_prefix(word) {
                    mode = which;
                    line = rest.trim();
                }
            }
            let mut path = line.trim_end_matches('/');
            path = path.strip_prefix("./").unwrap_or(path);
            (!path.is_empty()).then(|| (path.to_string(), mode))
        })
        .collect()
}

/// What `worktree-include` lines name for `repository` (by its real path).
pub fn configured_includes(repository: &str, includes: &[(PathBuf, Vec<String>)]) -> Vec<(String, IncludeMode)> {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let repo = real(Path::new(repository));
    includes
        .iter()
        .filter(|(r, _)| real(r) == repo)
        .flat_map(|(_, paths)| include_entries(&paths.join("\n")))
        .collect()
}

/// A path that stays in the repository: relative, no `..`, no `~`.
pub fn safe(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.starts_with('~')
        && !path.contains('\0')
        && !path.split('/').any(|p| p == ".." || p == "." || p == ".git")
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Included {
    pub linked: Vec<String>,
    pub copied: Vec<String>,
    /// Left out, and why: "../x: outside the repository".
    pub skipped: Vec<String>,
}

/// Bring `entries` from `repository` into the new worktree at `worktree`.
/// `ignored` says whether git ignores a path in the main checkout.
pub fn bring_in(entries: &[(String, IncludeMode)], repository: &str, worktree: &str, ignored: impl Fn(&str) -> bool) -> Included {
    let mut result = Included::default();
    let top = std::fs::canonicalize(repository).unwrap_or_else(|_| PathBuf::from(repository));
    for (path, mode) in entries {
        if !safe(path) {
            result.skipped.push(format!("{path}: outside the repository"));
            continue;
        }
        let source = Path::new(repository).join(path);
        let target = Path::new(worktree).join(path);
        let Ok(meta) = std::fs::metadata(&source) else {
            result.skipped.push(format!("{path}: not in the main checkout"));
            continue;
        };
        // Through a link of its own, it could point anywhere.
        let real = std::fs::canonicalize(&source).unwrap_or_default();
        if !(real == top || real.starts_with(&top)) {
            result.skipped.push(format!("{path}: leads outside the repository"));
            continue;
        }
        if !ignored(path) {
            result.skipped.push(format!("{path}: not ignored by git, so it is in the worktree already"));
            continue;
        }
        if std::fs::symlink_metadata(&target).is_ok() {
            result.skipped.push(format!("{path}: something is in its place in the worktree"));
            continue;
        }
        if let Some(parent) = target.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let link = *mode == IncludeMode::Link || (*mode == IncludeMode::Either && meta.is_dir());
        let done = if link {
            std::os::unix::fs::symlink(&source, &target).map(|_| result.linked.push(path.clone()))
        } else if meta.is_dir() {
            Command::new("cp").arg("-R").arg(&source).arg(&target).status().map(|_| result.copied.push(path.clone()))
        } else {
            std::fs::copy(&source, &target).map(|_| result.copied.push(path.clone()))
        };
        if let Err(e) = done {
            result.skipped.push(format!("{path}: {e}"));
        }
    }
    if !result.linked.is_empty() {
        exclude(&result.linked, repository);
    }
    result
}

const EXCLUDE_MARKER: &str = "# Linked into worktrees by Titan (.worktreeinclude)";

/// Links into git's exclude list, so the worktree's `git status` never
/// shows them and they can't be committed: a `.gitignore` line like
/// `node_modules/` matches only a folder, and a link is not one.
fn exclude(paths: &[String], repository: &str) {
    let common = git(&["rev-parse", "--path-format=absolute", "--git-common-dir"], repository, false)
        .unwrap_or_else(|_| format!("{repository}/.git"));
    let file = format!("{common}/info/exclude");
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let have: BTreeSet<&str> = text.lines().map(str::trim).collect();
    let missing: Vec<String> = paths.iter().map(|p| format!("/{p}")).filter(|p| !have.contains(p.as_str())).collect();
    if missing.is_empty() {
        return;
    }
    let mut out = text.clone();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    if !have.contains(EXCLUDE_MARKER) {
        out.push_str(EXCLUDE_MARKER);
        out.push('\n');
    }
    out.push_str(&missing.join("\n"));
    out.push('\n');
    let _ = std::fs::create_dir_all(format!("{common}/info"));
    let _ = std::fs::write(file, out);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_configs_includes_are_for_its_repository() {
        let repo = std::env::temp_dir().join(format!("titan-wi-{}", std::process::id()));
        std::fs::create_dir_all(&repo).unwrap();
        let includes = vec![
            (repo.clone(), vec!["node_modules".to_string(), "link packages/a/node_modules/".to_string()]),
            (PathBuf::from("/elsewhere"), vec![".env".to_string()]),
        ];
        let found = configured_includes(&repo.to_string_lossy(), &includes);
        assert_eq!(found, [("node_modules".to_string(), IncludeMode::Either), ("packages/a/node_modules".to_string(), IncludeMode::Link)]);
        assert!(configured_includes("/somewhere/else", &includes).is_empty());
    }

    #[test]
    fn reads_include_lines() {
        let entries = include_entries("# deps\nnode_modules/\ncopy .env\nlink ./build\n\n");
        assert_eq!(
            entries,
            vec![("node_modules".into(), IncludeMode::Either), (".env".into(), IncludeMode::Copy), ("build".into(), IncludeMode::Link)]
        );
        assert!(!safe("../x") && !safe("/etc") && !safe("a/.git/x") && safe("a/b"));
    }

    #[test]
    fn makes_and_removes_a_worktree() {
        let root = std::env::temp_dir().join(format!("titan-wt-{}", crate::control::new_key()));
        let repo = root.join("app");
        std::fs::create_dir_all(&repo).unwrap();
        let repo_s = repo.to_string_lossy().into_owned();
        let run = |args: &[&str]| assert!(Command::new("git").args(["-C", &repo_s]).args(args).output().unwrap().status.success(), "{args:?}");
        run(&["init", "-q", "-b", "main"]);
        std::fs::write(repo.join(".gitignore"), ".env\nnode_modules/\n").unwrap();
        std::fs::write(repo.join(INCLUDE_FILE), ".env\nnode_modules\n../escape\n").unwrap();
        std::fs::write(repo.join(".env"), "SECRET=1\n").unwrap();
        std::fs::create_dir_all(repo.join("node_modules/x")).unwrap();
        run(&["add", ".gitignore", INCLUDE_FILE]);
        run(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init"]);

        let tree = Worktree::create(&repo_s, "worker/fix-1", "HEAD").unwrap();
        assert!(tree.path.ends_with("app.worktrees/worker-fix-1"), "{}", tree.path);
        assert_eq!(std::fs::read_to_string(Path::new(&tree.path).join(".env")).unwrap(), "SECRET=1\n");
        assert!(std::fs::symlink_metadata(Path::new(&tree.path).join("node_modules")).unwrap().file_type().is_symlink());
        assert_eq!(tree.linked, vec!["node_modules".to_string()]);
        assert!(!tree.holds_work());
        // The .env copied in is the same as the main checkout's: nothing lost.
        assert_eq!(tree.changes(), Some(Changes::default()));
        std::fs::write(Path::new(&tree.path).join("new.txt"), "x").unwrap();
        std::fs::write(Path::new(&tree.path).join(".env"), "SECRET=2\n").unwrap();
        std::fs::create_dir_all(Path::new(&tree.path).join("target/debug")).unwrap();
        let changes = tree.changes().unwrap();
        assert_eq!((changes.uncommitted, changes.ignored.clone()), (1, vec![".env".to_string()]));
        assert!(changes.would_lose_files());
        assert_eq!(changes.lost(), "1 uncommitted change and 1 ignored file (.env)");
        std::fs::remove_file(Path::new(&tree.path).join("new.txt")).unwrap();
        std::fs::write(Path::new(&tree.path).join(".env"), "SECRET=1\n").unwrap();
        assert!(git_dirs(&tree.path).is_some());
        assert!(Worktree::create(&repo_s, "worker/fix-1", "HEAD").unwrap_err().contains("already"));
        tree.remove(false).unwrap();
        assert!(!tree.exists());
        assert!(git(&["rev-parse", "--verify", "--quiet", "refs/heads/worker/fix-1"], &repo_s, false).is_err(), "its branch went with it");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn lists_branches_and_starts_on_them() {
        let root = std::env::temp_dir().join(format!("titan-br-{}", crate::control::new_key()));
        let (origin, repo) = (root.join("origin"), root.join("app"));
        std::fs::create_dir_all(&origin).unwrap();
        let in_dir = |dir: &Path, args: &[&str]| {
            let out = Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).output().unwrap();
            assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        };
        in_dir(&origin, &["init", "-q", "-b", "main"]);
        in_dir(&origin, &["commit", "-q", "--allow-empty", "-m", "init"]);
        in_dir(&origin, &["branch", "feature/remote-only"]);
        in_dir(&root, &["clone", "-q", "origin", "app"]);
        in_dir(&repo, &["branch", "local-one"]);
        let repo_s = repo.to_string_lossy().into_owned();

        let listed = branches(&repo_s).unwrap();
        assert_eq!(listed.current.as_deref(), Some("main"));
        assert_eq!(listed.default_base.as_deref(), Some("origin/main"));
        assert_eq!(listed.bases(), vec!["origin/main".to_string(), "main".to_string()]);
        let main = listed.local.iter().find(|b| b.name == "main").unwrap();
        assert!(main.checked_out.as_deref().is_some_and(|f| f.ends_with("/app")), "{main:?}");
        assert!(listed.local.iter().any(|b| b.name == "local-one" && b.checked_out.is_none()));
        // origin/main has a local main: only the remote-only one is listed.
        let remote: Vec<_> = listed.remote.iter().map(|b| (b.name.as_str(), b.local_name.as_str())).collect();
        assert_eq!(remote, vec![("origin/feature/remote-only", "feature/remote-only")]);
        assert!(listed.has("feature/remote-only") && !listed.has("nope"));

        let existing = Worktree::start(&repo_s, Start::Existing("local-one".into())).unwrap();
        assert_eq!((existing.branch.as_str(), existing.made_branch), ("local-one", false));
        let tracked = Worktree::start(&repo_s, Start::Remote { name: "origin/feature/remote-only".into(), local: "feature/remote-only".into() }).unwrap();
        assert!(tracked.path.ends_with("app.worktrees/feature-remote-only") && tracked.made_branch, "{tracked:?}");
        assert_eq!(git(&["rev-parse", "--abbrev-ref", "@{upstream}"], &tracked.path, false).as_deref(), Ok("origin/feature/remote-only"));
        let after = branches(&repo_s).unwrap();
        assert!(after.local.iter().any(|b| b.name == "local-one" && b.checked_out.as_deref() == Some(existing.path.as_str())));
        assert!(Worktree::start(&repo_s, Start::Existing("nope".into())).unwrap_err().contains("no branch"));
        // on_branch: an existing free branch as it is, a busy one refused, else new.
        in_dir(&repo, &["branch", "space/free"]);
        let free = on_branch(&repo_s, "space/free").unwrap();
        assert_eq!((free.branch.as_str(), free.made_branch), ("space/free", false));
        assert!(on_branch(&repo_s, "space/free").unwrap_err().contains("checked out in"));
        let fresh = on_branch(&repo_s, "space/fresh").unwrap();
        assert!(fresh.made_branch);
        let _ = std::fs::remove_dir_all(&root);
    }
}
