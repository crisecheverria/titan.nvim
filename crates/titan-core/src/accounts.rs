//! Claude accounts (Swift's `ClaudeAccounts`): a name, the Claude config
//! folder it is signed in under (Claude Code keeps one login per folder,
//! `CLAUDE_CONFIG_DIR`), and the project folders it owns. From the config:
//!
//! ```text
//! claude-account = Work, ~/.claude
//! claude-account = Personal, ~/.claude-personal, ~/personal
//! space-hosts = Work, git.example.com, example.atlassian.net
//! ```
//!
//! `space-hosts`: what a new Space's sandbox may reach (besides Anthropic)
//! when the Space is made in a folder the account owns.
//!
//! A new session in a folder runs as the account owning it (the longest
//! match), anywhere else as the first. History is read from every
//! account's folder. A past session resumes as its owner: any folder but
//! the default is its own account's; the default folder was signed in as
//! each account in turn before they were split, so there its project
//! folder decides, and the transcript is copied into that account's folder
//! to resume it there.

use std::path::{Path, PathBuf};

use crate::home::ClaudeHome;
use crate::paths::home_dir;
use crate::session_tools::Past;
use crate::transcript::Carried;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub name: String,
    /// "~" allowed; "~/.claude" is the default login.
    pub config_dir: String,
    pub folders: Vec<String>,
    /// `space-hosts`: a new Space's hosts, in a folder it owns.
    pub space_hosts: Vec<String>,
}

pub fn expand(path: &str) -> PathBuf {
    match path.strip_prefix("~") {
        Some(rest) => home_dir().join(rest.trim_start_matches('/')),
        None => PathBuf::from(path),
    }
}

impl Account {
    /// `Name, config folder[, project folder…]`.
    pub fn parse(value: &str) -> Option<Self> {
        let mut parts = value.split(',').map(str::trim).filter(|p| !p.is_empty());
        let (name, config_dir) = (parts.next()?, parts.next()?);
        Some(Self { name: name.into(), config_dir: config_dir.into(), folders: parts.map(String::from).collect(), space_hosts: Vec::new() })
    }

    /// Its config line's value: `Name, config folder, project folders…`.
    pub fn line(&self) -> String {
        [self.name.as_str(), self.config_dir.as_str()].into_iter().chain(self.folders.iter().map(String::as_str)).collect::<Vec<_>>().join(", ")
    }

    /// The Claude folder: the default login (`CLAUDE_CONFIG_DIR` cleared)
    /// for `~/.claude`, else that folder.
    pub fn home(&self) -> ClaudeHome {
        let path = expand(&self.config_dir);
        if path == ClaudeHome::default_root().root { ClaudeHome::default_root() } else { ClaudeHome::at(path) }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Accounts {
    pub accounts: Vec<Account>,
}

impl Accounts {
    /// The config's, read now. A scripted check uses none unless it gives
    /// a config of its own (`TITAN_GPUI_CONFIG`): it must never run as the
    /// person's accounts or read their history.
    pub fn load() -> Self {
        if std::env::var_os("TITAN_GPUI_SCRIPT").is_some() && std::env::var_os("TITAN_GPUI_CONFIG").is_none() {
            return Self::default();
        }
        Self { accounts: crate::config::Settings::load().accounts }
    }

    /// More than one, so sessions are worth labelling.
    pub fn is_split(&self) -> bool {
        self.accounts.len() > 1
    }

    /// Whose a new session in `folder` is: the longest owning folder, else
    /// the first account; None with no accounts configured.
    /// The hosts a new Space in `folder` starts with: its account's.
    pub fn space_hosts_for(&self, folder: &Path) -> Vec<String> {
        self.for_folder(folder).map(|a| a.space_hosts.clone()).unwrap_or_default()
    }

    pub fn for_folder(&self, folder: &Path) -> Option<&Account> {
        let mut best: Option<(&Account, usize)> = None;
        for account in &self.accounts {
            for owned in &account.folders {
                let prefix = expand(owned);
                if folder.starts_with(&prefix) && best.is_none_or(|(_, len)| prefix.as_os_str().len() > len) {
                    best = Some((account, prefix.as_os_str().len()));
                }
            }
        }
        best.map(|(a, _)| a).or(self.accounts.first())
    }

    /// The Claude folder a Space's worker runs on outside the sandbox
    /// (Swift's `outsideAccount`): the Space's own account by name, else
    /// the one owning `folder`, else the folder Titan runs as. None (keep
    /// it in the sandbox) for an account Titan no longer knows.
    pub fn outside_home(&self, account_name: Option<&str>, folder: &Path) -> Option<ClaudeHome> {
        match account_name {
            Some(name) => self.accounts.iter().find(|a| a.name.eq_ignore_ascii_case(name)).map(Account::home),
            None => Some(self.for_folder(folder).map(Account::home).unwrap_or_else(ClaudeHome::current)),
        }
    }

    pub fn for_home(&self, home: &ClaudeHome) -> Option<&Account> {
        self.accounts.iter().find(|a| a.home().root == home.root)
    }

    /// Whose a past conversation is (Swift's `owner(of:)`).
    pub fn owner(&self, past: &Past) -> Option<&Account> {
        if self.is_split() && past.home.root == ClaudeHome::default_root().root {
            return self.for_folder(Path::new(&past.project));
        }
        self.for_home(&past.home)
    }

    /// Every Claude folder to list history from: the accounts', then the
    /// current and default ones, each once.
    pub fn homes(&self) -> Vec<ClaudeHome> {
        let mut homes: Vec<ClaudeHome> = Vec::new();
        for home in self.accounts.iter().map(Account::home).chain([ClaudeHome::current(), ClaudeHome::default_root()]) {
            if !homes.iter().any(|h| h.root == home.root) {
                homes.push(home);
            }
        }
        homes
    }

    /// Conversation `id` of the folder `cwd` in `home`, copied there from
    /// another account's Claude folder (or `saved`, the one it last ran
    /// under) when one of them has it, or more of it (`transcript::carry`).
    pub fn carry(&self, id: &str, cwd: &Path, home: &ClaudeHome, saved: Option<&ClaudeHome>) -> std::io::Result<Carried> {
        let mut homes = if self.accounts.is_empty() { Vec::new() } else { self.homes() };
        homes.extend(saved.cloned());
        crate::transcript::carry(id, cwd, &homes, home)
    }

    /// The folder to resume a past session under: its owner's, with the
    /// transcript copied there if it lives elsewhere (Swift's
    /// `resumeHome(for:)`). Its own folder when there is no owner or the
    /// copy fails.
    pub fn resume_home(&self, past: &Past) -> ClaudeHome {
        let Some(owner) = self.owner(past) else { return past.home.clone() };
        let home = owner.home();
        if home.root == past.home.root {
            return home;
        }
        let (Some(project), Some(file)) = (past.path.parent().and_then(|p| p.file_name()), past.path.file_name()) else { return past.home.clone() };
        let target = home.projects_dir().join(project).join(file);
        if !target.exists() && (std::fs::create_dir_all(target.parent().unwrap_or(&target)).is_err() || std::fs::copy(&past.path, &target).is_err()) {
            return past.home.clone();
        }
        home
    }
}

/// How `folder` is written in the config: `~/…` under the home folder.
pub fn tilde(folder: &Path) -> String {
    match folder.strip_prefix(home_dir()) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => folder.display().to_string(),
    }
}

/// The folder an account choice is remembered for: the Git repository
/// `folder` is in, so the choice holds anywhere in it, else the folder.
/// Never the home folder's repository (dotfiles), unless `folder` is home.
pub fn choice_folder(folder: &Path) -> PathBuf {
    let home = home_dir();
    folder
        .ancestors()
        .take_while(|a| *a != home || folder == home)
        .find(|a| a.join(".git").exists())
        .unwrap_or(folder)
        .to_path_buf()
}

/// Has the account named `name` own `folder` from now on: adds it to that
/// account's `claude-account` line in the config, and takes it off any
/// other's, where it would compete. Other lines stay as they are.
pub fn own_folder(name: &str, folder: &Path) -> std::io::Result<()> {
    let path = crate::config::path();
    let text = std::fs::read_to_string(&path)?;
    std::fs::write(&path, with_owner(&text, name, &tilde(folder)))
}

/// `text` with `folder` (as written) owned by account `name` only.
fn with_owner(text: &str, name: &str, folder: &str) -> String {
    let same = |a: &str| expand(a) == expand(folder);
    edit_lines(text, |mut account| {
        account.folders.retain(|f| !same(f));
        if account.name.eq_ignore_ascii_case(name) {
            account.folders.push(folder.to_string());
        }
        Some(account)
    })
}

/// Each `claude-account` line through `edit`: its account changed, or None
/// to take the line out. Lines it leaves as they were stay byte for byte,
/// comments and every other setting too.
fn edit_lines(text: &str, edit: impl Fn(Account) -> Option<Account>) -> String {
    text.split('\n')
        .filter_map(|line| {
            let Some((key, value)) = line.split_once('=') else { return Some(line.to_string()) };
            if line.trim_start().starts_with('#') || key.trim() != "claude-account" {
                return Some(line.to_string());
            }
            let Some(account) = Account::parse(value) else { return Some(line.to_string()) };
            let before = account.clone();
            match edit(account) {
                None => None,
                Some(after) if after == before => Some(line.to_string()),
                Some(after) => Some(format!("{} = {}", key.trim_end(), after.line())),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `text` with a new account, after the last one and its Space hosts (or
/// at the end).
fn with_account(text: &str, account: &Account) -> String {
    let line = format!("claude-account = {}", account.line());
    let mut lines: Vec<String> = text.split('\n').map(String::from).collect();
    let last = lines.iter().rposition(|l| {
        !l.trim_start().starts_with('#') && l.split_once('=').is_some_and(|(k, _)| matches!(k.trim(), "claude-account" | "space-hosts"))
    });
    match last {
        Some(i) => lines.insert(i + 1, line),
        None => {
            // Before the file's final newline, if it has one.
            let at = if lines.last().is_some_and(|l| l.is_empty()) { lines.len() - 1 } else { lines.len() };
            lines.insert(at, line);
        }
    }
    lines.join("\n")
}

fn edit_config(change: impl FnOnce(&str) -> String) -> std::io::Result<()> {
    let path = crate::config::path();
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&path, change(&text))
}

/// Adds the account `name`, signed in under `config_dir` (made when it
/// signs in). Refused when one has that name already.
pub fn add_account(name: &str, config_dir: &str) -> std::io::Result<()> {
    let (name, config_dir) = (name.trim(), config_dir.trim());
    if name.is_empty() || name.contains(',') || config_dir.is_empty() || config_dir.contains(',') {
        return Err(std::io::Error::other("an account needs a name and a Claude folder, neither with a comma"));
    }
    if crate::config::Settings::load().accounts.iter().any(|a| a.name.eq_ignore_ascii_case(name)) {
        return Err(std::io::Error::other(format!("there is an account named {name} already")));
    }
    let account = Account { name: name.into(), config_dir: config_dir.into(), folders: Vec::new(), space_hosts: Vec::new() };
    edit_config(|text| with_account(text, &account))
}

/// Takes the account `name` out of the config, its Space hosts too. Its
/// Claude folder, with its login and history, stays where it is.
pub fn remove_account(name: &str) -> std::io::Result<()> {
    edit_config(|text| with_space_hosts(&edit_lines(text, |a| (!a.name.eq_ignore_ascii_case(name)).then_some(a)), name, &[]))
}

/// The hosts new Spaces of account `name` start with; none takes its
/// `space-hosts` line out.
pub fn set_space_hosts(name: &str, hosts: &[String]) -> std::io::Result<()> {
    edit_config(|text| with_space_hosts(text, name, &crate::sandbox::clean_hosts(hosts)))
}

/// `text` with account `name`'s `space-hosts` line saying `hosts`: in place
/// of the one it had, else after its `claude-account` line, else at the end.
fn with_space_hosts(text: &str, name: &str, hosts: &[String]) -> String {
    let key_of = |line: &str| -> Option<(String, String)> {
        let (key, value) = line.split_once('=')?;
        (!line.trim_start().starts_with('#')).then(|| (key.trim().to_string(), value.trim().to_string()))
    };
    let first_field = |value: &str| value.split(',').next().unwrap_or("").trim().to_string();
    let is_its = |line: &str, key: &str| key_of(line).is_some_and(|(k, v)| k == key && first_field(&v).eq_ignore_ascii_case(name));
    let mut lines: Vec<String> = text.split('\n').map(String::from).collect();
    let at = lines.iter().position(|l| is_its(l, "space-hosts"));
    lines.retain(|l| !is_its(l, "space-hosts"));
    if hosts.is_empty() {
        return lines.join("\n");
    }
    let line = format!("space-hosts = {name}, {}", hosts.join(", "));
    let at = at.or_else(|| lines.iter().position(|l| is_its(l, "claude-account")).map(|i| i + 1)).unwrap_or_else(|| {
        // Before the file's final newline, if it has one.
        if lines.last().is_some_and(|l| l.is_empty()) { lines.len() - 1 } else { lines.len() }
    });
    lines.insert(at, line);
    lines.join("\n")
}

/// Account `name` no longer owns `folder`: new sessions there go by the
/// other accounts' folders, or the first account.
pub fn remove_folder(name: &str, folder: &str) -> std::io::Result<()> {
    edit_config(|text| {
        edit_lines(text, |mut a| {
            if a.name.eq_ignore_ascii_case(name) {
                a.folders.retain(|f| expand(f) != expand(folder));
            }
            Some(a)
        })
    })
}

/// Who is signed in under `home`, as Claude Code keeps it: the email, and
/// the organisation when there is one. None when nobody is.
pub fn signed_in(home: &ClaudeHome) -> Option<String> {
    let text = std::fs::read_to_string(home.config_file()).ok()?;
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;
    let account = &json["oauthAccount"];
    let email = account["emailAddress"].as_str().filter(|e| !e.is_empty())?;
    Some(match account["organizationName"].as_str().map(str::trim).filter(|o| !o.is_empty()) {
        Some(org) => format!("{email} · {org}"),
        None => email.to_string(),
    })
}

/// The shell command that signs `home` in (`claude auth login`), under its
/// own Claude folder; the default login with CLAUDE_CONFIG_DIR cleared.
pub fn login_command(home: &ClaudeHome) -> String {
    match &home.config_dir_override {
        Some(_) => format!("CLAUDE_CONFIG_DIR='{}' claude auth login", home.root.display().to_string().replace('\'', "'\\''")),
        None => "env -u CLAUDE_CONFIG_DIR claude auth login".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn space_hosts_are_kept_by_account() {
        let text = "claude-account = Work, ~/.claude\nclaude-account = Personal, ~/.claude-personal, ~/personal\ntheme = x\n";
        let hosts = vec!["git.example.com".to_string(), "example.atlassian.net".to_string()];
        let set = with_space_hosts(text, "work", &hosts);
        assert_eq!(set, "claude-account = Work, ~/.claude\nspace-hosts = work, git.example.com, example.atlassian.net\nclaude-account = Personal, ~/.claude-personal, ~/personal\ntheme = x\n");
        // Set again: in place; emptied: gone.
        let again = with_space_hosts(&set, "Work", &hosts[..1]);
        assert_eq!(again, "claude-account = Work, ~/.claude\nspace-hosts = Work, git.example.com\nclaude-account = Personal, ~/.claude-personal, ~/personal\ntheme = x\n");
        assert_eq!(with_space_hosts(&again, "Work", &[]), text);
        // Read back: on the account, and a new Space in its folder gets them.
        let settings = crate::config::Settings::parse(&again);
        let all = Accounts { accounts: settings.accounts };
        assert_eq!(all.accounts[0].space_hosts, vec!["git.example.com".to_string()]);
        assert_eq!(all.space_hosts_for(Path::new("/elsewhere")), vec!["git.example.com".to_string()]);
        assert!(all.space_hosts_for(&home_dir().join("personal/app")).is_empty());
    }
    use std::time::SystemTime;

    #[test]
    fn a_folder_owned_by_one_account() {
        let text = "font-size = 13\n# claude-account = Old, ~/.old\nclaude-account = Work, ~/.claude\nclaude-account = Personal, ~/.claude-personal, ~/personal, ~/code/side\n";
        let moved = with_owner(text, "work", "~/code/side");
        assert_eq!(
            moved,
            "font-size = 13\n# claude-account = Old, ~/.old\nclaude-account = Work, ~/.claude, ~/code/side\nclaude-account = Personal, ~/.claude-personal, ~/personal\n"
        );
        // Already its: stays once.
        assert_eq!(with_owner(&moved, "Work", "~/code/side"), moved);
        // An account the config doesn't have: nothing changes but the other's line.
        assert_eq!(with_owner(text, "Nobody", "~/elsewhere"), text);
    }

    #[test]
    fn adding_and_removing_accounts_and_folders() {
        let text = "font-size = 13\nclaude-account = Work, ~/.claude\nclaude-account = Personal, ~/.claude-personal, ~/personal, ~/code/side\ntheme = x\n";
        let side = Account { name: "Side".into(), config_dir: "~/.claude-side".into(), folders: vec![], space_hosts: vec![] };
        let added = with_account(text, &side);
        assert_eq!(
            added,
            "font-size = 13\nclaude-account = Work, ~/.claude\nclaude-account = Personal, ~/.claude-personal, ~/personal, ~/code/side\nclaude-account = Side, ~/.claude-side\ntheme = x\n"
        );
        assert_eq!(with_account("theme = x\n", &side), "theme = x\nclaude-account = Side, ~/.claude-side\n");
        let removed = edit_lines(&added, |a| (a.name != "Personal").then_some(a));
        assert_eq!(removed, "font-size = 13\nclaude-account = Work, ~/.claude\nclaude-account = Side, ~/.claude-side\ntheme = x\n");
        let unowned = edit_lines(text, |mut a| {
            a.folders.retain(|f| f != "~/code/side");
            Some(a)
        });
        assert_eq!(unowned, "font-size = 13\nclaude-account = Work, ~/.claude\nclaude-account = Personal, ~/.claude-personal, ~/personal\ntheme = x\n");
    }

    #[test]
    fn who_is_signed_in_and_how_to_sign_in() {
        let dir = std::env::temp_dir().join(format!("titan-signed-in-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let home = ClaudeHome::at(dir.clone());
        assert_eq!(signed_in(&home), None);
        std::fs::write(dir.join(".claude.json"), r#"{"oauthAccount": {"emailAddress": "a@b.c", "organizationName": "Org"}}"#).unwrap();
        assert_eq!(signed_in(&home).as_deref(), Some("a@b.c · Org"));
        assert_eq!(login_command(&home), format!("CLAUDE_CONFIG_DIR='{}' claude auth login", dir.display()));
        assert_eq!(login_command(&ClaudeHome::default_root()), "env -u CLAUDE_CONFIG_DIR claude auth login");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn folders_as_the_config_writes_them() {
        let home = home_dir();
        assert_eq!(tilde(&home.join("code/app")), "~/code/app");
        assert_eq!(tilde(&home), "~");
        assert_eq!(tilde(Path::new("/opt/x")), "/opt/x");
    }

    #[test]
    fn outside_workers_use_the_spaces_account() {
        let all = accounts();
        let home = home_dir();
        assert_eq!(all.outside_home(None, &home.join("personal/app")).unwrap().root, home.join(".claude-personal"));
        assert_eq!(all.outside_home(Some("work"), &home.join("personal/app")).unwrap().root, ClaudeHome::default_root().root);
        assert!(all.outside_home(Some("Gone"), &home).is_none());
    }

    fn accounts() -> Accounts {
        Accounts {
            accounts: vec![
                Account::parse("Work, ~/.claude").unwrap(),
                Account::parse("Personal, ~/.claude-personal, ~/personal, ~/personal/work-ish/../x").unwrap(),
            ],
        }
    }

    #[test]
    fn parsing_and_homes() {
        let a = accounts();
        assert_eq!(a.accounts[1].folders, ["~/personal", "~/personal/work-ish/../x"]);
        assert!(Account::parse("JustAName").is_none());
        assert_eq!(a.accounts[0].home(), ClaudeHome::default_root(), "~/.claude is the default login");
        assert_eq!(a.accounts[1].home().root, home_dir().join(".claude-personal"));
        assert!(a.accounts[1].home().config_dir_override.is_some());
    }

    #[test]
    fn whose_folder() {
        let a = accounts();
        assert_eq!(a.for_folder(&home_dir().join("personal/titan")).unwrap().name, "Personal");
        assert_eq!(a.for_folder(&home_dir().join("projects/x")).unwrap().name, "Work", "unclaimed: the first");
        assert_eq!(a.for_folder(&home_dir().join("personalia")).unwrap().name, "Work", "a folder, not a string prefix");
        assert!(Accounts::default().for_folder(Path::new("/x")).is_none());
    }

    #[test]
    fn resuming_under_the_owner() {
        let dir = std::env::temp_dir().join(format!("titan-accounts-{}", std::process::id()));
        let (mixed, own) = (dir.join("mixed"), dir.join("own"));
        let transcript = mixed.join("projects/-p-personal-x/s1.jsonl");
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        std::fs::write(&transcript, "{}\n").unwrap();
        let accounts = Accounts {
            accounts: vec![
                Account { name: "Work".into(), config_dir: mixed.to_string_lossy().into(), folders: vec![], space_hosts: vec![] },
                Account { name: "Personal".into(), config_dir: own.to_string_lossy().into(), folders: vec!["/p/personal".into()], space_hosts: vec![] },
            ],
        };
        let past = Past { id: "s1".into(), path: transcript.clone(), project: "/p/personal/x".into(), summary: None, modified: SystemTime::now(), home: ClaudeHome::at(&mixed) };
        // Not the default folder: the folder's own account, wherever the project is.
        assert_eq!(accounts.owner(&past).unwrap().name, "Work");
        assert_eq!(accounts.resume_home(&past).root, mixed);
        std::fs::remove_dir_all(&dir).ok();
    }
}
